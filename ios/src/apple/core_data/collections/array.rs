//! Core `NSArray` and `NSMutableArray` storage, construction, indexing, mutation, and enumeration.
//!
//! Used by `super::register` and across Apple framework modules (via `array_from`, `array_items`,
//! `array_autoreleased`, `set_array_items`, and `is_array`). Foreign class-cluster subclasses are
//! accessed through their primitive methods.
//!
//! Uses `super` helpers, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::libc::variadic`.
//!
//! Main parts, in order: constants and variadic trampolines, public array helpers, sibling storage
//! and mutation helpers, `register_methods`, and Objective-C `NSArray`/`NSMutableArray` methods.

use std::collections::HashSet;
use std::sync::{Mutex, Once, OnceLock};

use super::subclasses::make_with_initializer;
use super::{
    answers, array_bounds, classes, count_of, isa, keep_all, keeps_our_storage, keys_equal, let_go_all, nil_entry,
    nil_terminated, out_of_range, printing, raise_named, PrimitiveSelector, COUNT_SELECTOR, NOT_FOUND, PAYLOAD_OFFSET,
};
use crate::apple::core_data::string::{self, Range};
use crate::apple::core_data::system_version::newer_rules;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// Maximum entries read from a foreign collection via its primitive `count` / `objectAtIndex:`.
const MAX_FOREIGN_ITEMS: usize = 16 * 1024 * 1024;
/// The initializer every way of filling an array can go through.
const INITIALIZER: &str = "initWithObjects:count:";

static OBJECT_AT_SELECTOR: PrimitiveSelector = PrimitiveSelector("objectAtIndex:", OnceLock::new());
static RAW_ARRAYS: Mutex<Option<HashSet<Id>>> = Mutex::new(None);
static UNRETAINED_ARRAYS: Mutex<Option<HashSet<Id>>> = Mutex::new(None);

crate::apple_system::libc::variadic!(ios_array_with_objects, 3, ios_array_with_objects_impl);
crate::apple_system::libc::variadic!(ios_array_init_with_objects, 3, ios_array_init_with_objects_impl);

/// Creates a new immutable `NSArray` holding and retaining every element in `list`.
pub fn array_from(list: &[Id]) -> Id {
    let object = runtime::alloc_instance(classes().array);
    keep_all(list);
    *items(object) = list.to_vec();
    object
}

/// Creates a new immutable `NSArray` holding raw pointer/integer values without retaining them.
pub fn array_from_raw(list: &[Id]) -> Id {
    let object = runtime::alloc_instance(classes().array);
    *items(object) = list.to_vec();
    RAW_ARRAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(object);
    object
}

/// Creates a new immutable `NSArray` of objects whose lifetime is owned by their parent container.
pub fn array_from_unretained(list: &[Id]) -> Id {
    let object = runtime::alloc_instance(classes().array);
    *items(object) = list.to_vec();
    UNRETAINED_ARRAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(object);
    object
}

/// Marks an existing array object as storing raw non-object pointer/integer values.
pub fn mark_raw_array(object: Id) {
    if object != 0 {
        RAW_ARRAYS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashSet::new)
            .insert(object);
    }
}

/// Reports whether `object` stores raw non-object pointer/integer values rather than Objective-C objects.
pub fn is_raw_array(object: Id) -> bool {
    RAW_ARRAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|set| set.contains(&object))
}

/// Creates a new autoreleased `NSArray` holding and retaining every element in `list`.
pub fn array_autoreleased(list: &[Id]) -> Id {
    counted::autorelease(array_from(list))
}

/// Reads every entry of an `NSArray` (or foreign array subclass via its primitive methods).
pub fn array_items(object: Id) -> Vec<Id> {
    if object == 0 {
        return Vec::new();
    }
    if !our_list(object) && answers(object, "objectAtIndex:") {
        let count = runtime::send(object, "count", &[]);
        // A foreign count is the game's word: guard against absurd values before iterating.
        if count > MAX_FOREIGN_ITEMS {
            static WARNED: Once = Once::new();
            WARNED.call_once(|| {
                crate::log!(
                    "a foreign collection says it has {count} entries; reading none (more than {MAX_FOREIGN_ITEMS})"
                )
            });
            return Vec::new();
        }
        return (0..count)
            .map(|index| runtime::send(object, "objectAtIndex:", &[index]))
            .collect();
    }
    items(object).clone()
}

/// Replaces a mutable array's items with `list`, retaining new entries and releasing replaced ones.
pub fn set_array_items(object: Id, list: Vec<Id>) {
    let raw = is_raw_array(object);
    if !raw {
        keep_all(&list);
    }
    let old = std::mem::replace(items(object), list);
    note_mutation(object);
    if !raw {
        let_go_all(&old);
    }
}

fn clean_up_array(object: Id) {
    let pointer = unsafe {
        std::mem::replace(
            &mut *((object + PAYLOAD_OFFSET) as *mut *mut ArrayStorage),
            std::ptr::null_mut(),
        )
    };
    let unretained = UNRETAINED_ARRAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|set| set.remove(&object));
    let raw = RAW_ARRAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|set| set.remove(&object));
    if !pointer.is_null() {
        let old = unsafe { Box::from_raw(pointer) };
        if !unretained && !raw {
            let_go_all(&old.items);
        }
    }
}

/// Replaces an array's backing list directly when the caller already manages element ownership.
pub fn replace_array_items_unretained(object: Id, list: Vec<Id>) {
    *items(object) = list;
    note_mutation(object);
}

/// Reports whether `object` is an instance of `NSArray` or any subclass.
pub fn is_array(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let class = isa(object);
    let ours = classes();
    if class == ours.array || class == ours.mutable_array {
        return true;
    }
    let runtime_state = lock();
    runtime_state.is_subclass(class, ours.array)
}

#[derive(Default)]
struct ArrayStorage {
    items: Vec<Id>,
    mutations: usize,
}

fn storage(object: Id) -> &'static mut ArrayStorage {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut ArrayStorage;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::default());
        }
        &mut **slot
    }
}

pub(super) fn items(object: Id) -> &'static mut Vec<Id> {
    &mut storage(object).items
}

pub(super) fn note_mutation(object: Id) {
    let state = storage(object);
    state.mutations = state.mutations.wrapping_add(1);
}

pub(super) fn mutations_address(object: Id) -> usize {
    &storage(object).mutations as *const usize as usize
}

/// Reports whether an array stores entries in our backing vector rather than custom primitives.
///
/// Our own classes match by class pointer without locking; subclasses stay on the fast path only
/// while both `count` and `objectAtIndex:` still point to our implementations.
pub(super) fn our_list(object: Id) -> bool {
    let class = isa(object);
    let ours = classes();
    class == ours.array
        || class == ours.mutable_array
        || (keeps_our_storage(object, &COUNT_SELECTOR, array_count as usize)
            && keeps_our_storage(object, &OBJECT_AT_SELECTOR, array_object_at as usize))
}

/// Removes entries selected by `gone`, dispatching through `removeObjectAtIndex:` for foreign arrays.
pub(super) fn remove_where(this: Id, mut gone: impl FnMut(usize, Id) -> bool) {
    if our_list(this) {
        // Read by index instead of holding a borrow: `gone` may run game code (`-isEqual:`).
        let (mut kept, mut removed) = (Vec::new(), Vec::new());
        let mut index = 0;
        while let Some(&item) = items(this).get(index) {
            if gone(index, item) {
                removed.push(item);
            } else {
                kept.push(item);
            }
            index += 1;
        }
        *items(this) = kept;
        if !removed.is_empty() {
            note_mutation(this);
        }
        let_go_all(&removed);
    } else {
        let list = array_items(this);
        let doomed: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|&(index, &item)| gone(index, item))
            .map(|(index, _)| index)
            .collect();
        for index in doomed.into_iter().rev() {
            runtime::send(this, "removeObjectAtIndex:", &[index]);
        }
    }
}

/// Appends entries, dispatching through `insertObject:atIndex:` for foreign mutable arrays.
pub(super) fn append_all(this: Id, extra: Vec<Id>) {
    if our_list(this) {
        if !extra.is_empty() {
            keep_all(&extra);
            items(this).extend(extra);
            note_mutation(this);
        }
    } else {
        for item in extra {
            runtime::send(this, "insertObject:atIndex:", &[item, count_of(this)]);
        }
    }
}

/// Writes `list` back into an array in order (used after in-place sorting).
pub(super) fn put_back(this: Id, list: Vec<Id>) {
    if our_list(this) {
        *items(this) = list;
        note_mutation(this);
    } else {
        for (index, item) in list.into_iter().enumerate() {
            runtime::send(this, "replaceObjectAtIndex:withObject:", &[index, item]);
        }
    }
}

/// Returns the first index whose entry satisfies `hit`, or `NOT_FOUND`.
pub(super) fn position_of(this: Id, mut hit: impl FnMut(Id) -> bool) -> usize {
    if !our_list(this) {
        return array_items(this).into_iter().position(hit).unwrap_or(NOT_FOUND);
    }
    let mut index = 0;
    while let Some(&entry) = items(this).get(index) {
        if hit(entry) {
            return index;
        }
        index += 1;
    }
    NOT_FOUND
}

pub(super) fn register_methods(array: Class, mutable_array: Class) {
    sweeper::sweep_releasing_class(array, clean_up_array);
    sweeper::sweep_releasing_class(mutable_array, clean_up_array);
    methods(
        array,
        &[
            ("init", array_init as usize),
            ("initWithObjects:count:", array_init_with_objects_count as usize),
            ("initWithObjects:", ios_array_init_with_objects as usize),
            ("initWithArray:", array_init_with_array as usize),
            ("count", array_count as usize),
            ("objectAtIndex:", array_object_at as usize),
            ("objectAtIndexedSubscript:", array_subscript as usize),
            ("firstObject", array_first as usize),
            ("lastObject", array_last as usize),
            ("containsObject:", array_contains as usize),
            ("indexOfObject:", array_index_of as usize),
            ("copyWithZone:", array_copy as usize),
            ("mutableCopyWithZone:", array_mutable_copy as usize),
            ("countByEnumeratingWithState:objects:count:", array_enumerate as usize),
            ("getObjects:range:", array_get_objects as usize),
            ("description", array_description as usize),
        ],
    );
    class_methods(
        array,
        &[
            ("array", array_empty as usize),
            ("arrayWithObject:", array_with_object as usize),
            ("arrayWithObjects:count:", array_with_objects_count as usize),
            ("arrayWithObjects:", ios_array_with_objects as usize),
            ("arrayWithArray:", array_with_array as usize),
        ],
    );
    methods(
        mutable_array,
        &[
            ("addObject:", array_add as usize),
            ("insertObject:atIndex:", array_insert as usize),
            ("removeObjectAtIndex:", array_remove_at as usize),
            ("removeObject:", array_remove_object as usize),
            ("removeAllObjects", array_remove_all as usize),
            ("removeLastObject", array_remove_last as usize),
            ("replaceObjectAtIndex:withObject:", array_replace as usize),
            ("setObject:atIndexedSubscript:", array_set_subscript as usize),
            ("addObjectsFromArray:", array_add_all as usize),
            ("initWithCapacity:", array_init_capacity as usize),
        ],
    );
    class_methods(mutable_array, &[("arrayWithCapacity:", array_with_capacity as usize)]);
}

#[no_mangle]
pub(super) extern "C" fn ios_array_with_objects_impl(class: Class, _: Sel, first: Id, arguments: *const u64) -> Id {
    let list = nil_terminated(first, arguments);
    if let Some(made) = make_with_initializer(class, &[(INITIALIZER, &[list.as_ptr() as usize, list.len()])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    *items(object) = list;
    keep_all(items(object));
    counted::autorelease(object)
}

#[no_mangle]
pub(super) extern "C" fn ios_array_init_with_objects_impl(this: Id, _: Sel, first: Id, arguments: *const u64) -> Id {
    *items(this) = nil_terminated(first, arguments);
    keep_all(items(this));
    this
}

pub(super) extern "C" fn array_remove_all(this: Id, _: Sel) {
    if our_list(this) {
        let removed = std::mem::take(items(this));
        if !removed.is_empty() {
            note_mutation(this);
        }
        let_go_all(&removed);
    } else {
        remove_where(this, |_, _| true);
    }
}

extern "C" fn array_init(this: Id, _: Sel) -> Id {
    items(this);
    this
}

extern "C" fn array_empty(class: Class, _: Sel) -> Id {
    if let Some(made) = make_with_initializer(class, &[(INITIALIZER, &[0, 0]), ("init", &[])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    items(object);
    counted::autorelease(object)
}

extern "C" fn array_with_object(class: Class, _: Sel, item: Id) -> Id {
    if let Some(made) = make_with_initializer(class, &[(INITIALIZER, &[&item as *const Id as usize, 1])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    counted::keep(item);
    items(object).push(item);
    counted::autorelease(object)
}

extern "C" fn array_with_objects_count(class: Class, selector: Sel, list: *const Id, count: usize) -> Id {
    make_with_initializer(class, &[(INITIALIZER, &[list as usize, count])]).unwrap_or_else(|| {
        counted::autorelease(array_init_with_objects_count(
            runtime::alloc_instance(class),
            selector,
            list,
            count,
        ))
    })
}

/// Initializes an array from `count` pointers, raising `NSInvalidArgumentException` on nil.
extern "C" fn array_init_with_objects_count(this: Id, _: Sel, list: *const Id, count: usize) -> Id {
    let entries = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(list, count) }.to_vec()
    };
    if let Some(index) = entries.iter().position(|&item| item == 0) {
        raise_named(
            "NSInvalidArgumentException",
            format!("*** -[NSArray initWithObjects:count:]: attempt to insert nil object from objects[{index}]"),
        );
        return 0;
    }
    keep_all(&entries);
    *items(this) = entries;
    this
}

extern "C" fn array_with_array(class: Class, _: Sel, other: Id) -> Id {
    let list = array_items(other);
    let given = [list.as_ptr() as usize, list.len()];
    if let Some(made) = make_with_initializer(class, &[("initWithArray:", &[other]), (INITIALIZER, &given)]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    *items(object) = list;
    keep_all(items(object));
    counted::autorelease(object)
}

extern "C" fn array_init_with_array(this: Id, _: Sel, other: Id) -> Id {
    *items(this) = array_items(other);
    keep_all(items(this));
    this
}

extern "C" fn array_count(this: Id, _: Sel) -> usize {
    items(this).len()
}

/// Reads an array entry, raising `NSRangeException` when `index` is out of bounds.
extern "C" fn array_object_at(this: Id, _: Sel, index: usize) -> Id {
    match items(this).get(index) {
        Some(&item) => item,
        None => {
            out_of_range("objectAtIndex:", index, items(this).len());
            0
        }
    }
}

/// `list[index]` is `-objectAtIndex:`, which a class with storage of its own answers itself.
extern "C" fn array_subscript(this: Id, selector: Sel, index: usize) -> Id {
    if newer_rules() && our_list(this) && index >= count_of(this) {
        // iOS 26 and later name their own check in the message.
        let bounds = array_bounds(count_of(this));
        let reason = format!("*** __boundsFail: index {index} beyond bounds {bounds}");
        raise_named("NSRangeException", reason);
        return 0;
    }
    if our_list(this) {
        array_object_at(this, selector, index)
    } else {
        runtime::send(this, "objectAtIndex:", &[index])
    }
}

/// Returns the first or last entry of an array, or nil when empty.
fn end_entry(this: Id, last: bool) -> Id {
    if our_list(this) {
        let list = items(this);
        return if last { list.last() } else { list.first() }.copied().unwrap_or(0);
    }
    match count_of(this) {
        0 => 0,
        count => runtime::send(this, "objectAtIndex:", &[if last { count - 1 } else { 0 }]),
    }
}

extern "C" fn array_first(this: Id, _: Sel) -> Id {
    end_entry(this, false)
}

extern "C" fn array_last(this: Id, _: Sel) -> Id {
    end_entry(this, true)
}

extern "C" fn array_contains(this: Id, selector: Sel, item: Id) -> bool {
    array_index_of(this, selector, item) != NOT_FOUND
}

extern "C" fn array_index_of(this: Id, _: Sel, item: Id) -> usize {
    position_of(this, |entry| keys_equal(entry, item))
}

/// Returns a retained self for immutable `NSArray` and an immutable copy for mutable subclasses.
extern "C" fn array_copy(this: Id, _: Sel, _zone: usize) -> Id {
    if isa(this) == classes().array {
        return counted::retain(this);
    }
    array_from(&array_items(this))
}

extern "C" fn array_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let object = runtime::alloc_instance(classes().mutable_array);
    let list = array_items(this);
    keep_all(&list);
    *items(object) = list;
    object
}

/// Fast enumeration over `{ state, itemsPtr, mutationsPtr, extra[5] }`.
extern "C" fn array_enumerate(this: Id, _: Sel, state: *mut [usize; 8], buffer: *mut Id, length: usize) -> usize {
    unsafe {
        let start = (*state)[0];
        let ours = our_list(this);
        // Also for an empty list: .NET reads the change counter before it looks at the count.
        (*state)[2] = if ours {
            mutations_address(this)
        } else {
            (&(*state)[3]) as *const usize as usize
        };
        let total = if ours { items(this).len() } else { count_of(this) };
        if start >= total {
            return 0;
        }
        // Swift brings no room of its own: it asks for the array's entries where they lie.
        if buffer.is_null() || length == 0 {
            if !ours {
                return 0;
            }
            (*state)[0] = total;
            (*state)[1] = items(this)[start..].as_ptr() as usize;
            return total - start;
        }
        let count = (total - start).min(length);
        for index in 0..count {
            *buffer.add(index) = if ours {
                items(this)[start + index]
            } else {
                runtime::send(this, "objectAtIndex:", &[start + index])
            };
        }
        (*state)[0] = start + count;
        (*state)[1] = buffer as usize;
        count
    }
}

/// Copies a range of entries into `out`, raising `NSRangeException` if past the end.
extern "C" fn array_get_objects(this: Id, _: Sel, out: *mut Id, range: Range) {
    let list = array_items(this);
    let end = range.location.saturating_add(range.length);
    if end > list.len() {
        out_of_range("getObjects:range:", end.saturating_sub(1), list.len());
        return;
    }
    if !out.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(list[range.location..end].as_ptr(), out, range.length) };
    }
}

extern "C" fn array_add(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return nil_entry("-[NSMutableArray addObject:]");
    }
    if our_list(this) {
        counted::keep(item);
        items(this).push(item);
        note_mutation(this);
    } else {
        runtime::send(this, "insertObject:atIndex:", &[item, count_of(this)]);
    }
}

extern "C" fn array_insert(this: Id, _: Sel, item: Id, index: usize) {
    if item == 0 {
        return nil_entry("-[NSMutableArray insertObject:atIndex:]");
    }
    let list = items(this);
    if index > list.len() {
        return out_of_range("insertObject:atIndex:", index, list.len());
    }
    counted::keep(item);
    list.insert(index, item);
    note_mutation(this);
}

extern "C" fn array_remove_at(this: Id, _: Sel, index: usize) {
    let list = items(this);
    if index >= list.len() {
        return super::range_out_of_bounds("NSMutableArray", "removeObjectsInRange:", index, 1, list.len());
    }
    let removed = list.remove(index);
    note_mutation(this);
    let_go_all(&[removed]);
}

/// Removes every entry equal to `item`.
extern "C" fn array_remove_object(this: Id, _: Sel, item: Id) {
    remove_where(this, |_, entry| keys_equal(entry, item));
}

extern "C" fn array_remove_last(this: Id, _: Sel) {
    if our_list(this) {
        let removed = items(this).pop();
        if removed.is_some() {
            note_mutation(this);
        }
        let_go_all(removed.as_slice());
    } else if let Some(last) = count_of(this).checked_sub(1) {
        runtime::send(this, "removeObjectAtIndex:", &[last]);
    }
}

extern "C" fn array_replace(this: Id, _: Sel, index: usize, item: Id) {
    if item == 0 {
        return nil_entry("-[NSMutableArray replaceObjectAtIndex:withObject:]");
    }
    let list = items(this);
    match list.get_mut(index) {
        Some(slot) => {
            counted::keep(item);
            let old = std::mem::replace(slot, item);
            note_mutation(this);
            let_go_all(&[old]);
        }
        None => out_of_range("replaceObjectAtIndex:withObject:", index, list.len()),
    }
}

/// Replaces the entry at `index`, or appends when `index == count`.
extern "C" fn array_set_subscript(this: Id, selector: Sel, item: Id, index: usize) {
    if index == count_of(this) {
        array_add(this, selector, item);
    } else {
        runtime::send(this, "replaceObjectAtIndex:withObject:", &[index, item]);
    }
}

/// Appends and retains every entry of another array.
extern "C" fn array_add_all(this: Id, _: Sel, other: Id) {
    append_all(this, array_items(other));
}

extern "C" fn array_init_capacity(this: Id, _: Sel, capacity: usize) -> Id {
    items(this).reserve(capacity.min(1 << 20));
    this
}

extern "C" fn array_with_capacity(class: Class, _: Sel, capacity: usize) -> Id {
    if let Some(made) = make_with_initializer(class, &[("initWithCapacity:", &[capacity])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    items(object).reserve(capacity.min(1 << 20));
    counted::autorelease(object)
}

extern "C" fn array_description(this: Id, _: Sel) -> Id {
    string::make(&printing::list_text(&array_items(this), "(", ")", 0))
}
