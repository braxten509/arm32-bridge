//! PhotoKit fetch results, change objects, diff details, placeholders, persistent changes, and cloud identifier mappings.
//!
//! Used by `super::register` and `super::resources`. Uses `core_data::{collections, string}`,
//! `services::extras`, `shared::{counted, described, object, properties}`, `apple_objects`, and
//! `apple_system::mach`.
//!
//! Main parts, in order: `FetchResult` item storage, class tables, `register`, `PHFetchResult`
//! enumeration and indexing, `PHFetchResultChangeDetails` real diffing, and cloud/persistent APIs.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::{ACCESS_USER_DENIED, PHOTOS_ERROR_DOMAIN};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

#[repr(C)]
#[derive(Clone, Copy)]
struct IndexRange {
    location: usize,
    length: usize,
}

static FETCH_ITEMS: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);
static MOVE_PAIRS: Mutex<Option<HashMap<Id, Vec<(usize, usize)>>>> = Mutex::new(None);

const CHANGE_CLASSES: &[Described] = &[
    Described {
        name: "PHObjectPlaceholder",
        parent: "PHObject",
        ..BARE
    },
    Described {
        name: "PHFetchResult",
        ..BARE
    },
    Described {
        name: "PHChange",
        of_object: &[
            ("changeDetailsForObject:", Answer::Nothing),
            ("changeDetailsForFetchResult:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PHObjectChangeDetails",
        properties: &[
            ("objectBeforeChanges", Kind::Strong),
            ("objectAfterChanges", Kind::Strong),
            ("assetContentChanged", Kind::Flag(false)),
            ("objectWasDeleted", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "PHFetchResultChangeDetails",
        properties: &[
            ("fetchResultBeforeChanges", Kind::Strong),
            ("fetchResultAfterChanges", Kind::Strong),
            ("hasIncrementalChanges", Kind::Flag(true)),
            ("removedIndexes", Kind::Strong),
            ("removedObjects", Kind::Copied),
            ("insertedIndexes", Kind::Strong),
            ("insertedObjects", Kind::Copied),
            ("changedIndexes", Kind::Strong),
            ("changedObjects", Kind::Copied),
            ("hasMoves", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "PHPersistentChangeToken",
        properties: &[("tokenVersion", Kind::Whole(1))],
        ..BARE
    },
    Described {
        name: "PHPersistentObjectChangeDetails",
        properties: &[
            ("objectType", Kind::Whole(0)),
            ("insertedLocalIdentifiers", Kind::Copied),
            ("updatedLocalIdentifiers", Kind::Copied),
            ("deletedLocalIdentifiers", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PHPersistentChange",
        properties: &[("changeToken", Kind::Strong)],
        of_object: &[(
            "changeDetailsForObjectType:error:",
            Answer::Fails(
                1,
                PHOTOS_ERROR_DOMAIN,
                ACCESS_USER_DENIED,
                "Access to photos was denied.",
            ),
        )],
        ..BARE
    },
    Described {
        name: "PHPersistentChangeFetchResult",
        of_object: &[("enumerateChangesWithBlock:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "PHCloudIdentifier",
        properties: &[("stringValue", Kind::Copied)],
        of_object: &[("archivalStringValue", Answer::Same("stringValue"))],
        ..BARE
    },
    Described {
        name: "PHCloudIdentifierMapping",
        properties: &[("cloudIdentifier", Kind::Strong), ("error", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "PHLocalIdentifierMapping",
        properties: &[("localIdentifier", Kind::Copied), ("error", Kind::Strong)],
        ..BARE
    },
];

/// Registers `PHFetchResult`, `PHChange`, details, placeholders, persistent changes, and cloud IDs.
pub(super) fn register() {
    describe(CHANGE_CLASSES);

    let fetch = runtime::class_named("PHFetchResult");
    methods(
        fetch,
        &[
            ("count", fetch_count as usize),
            ("objectAtIndex:", fetch_object_at as usize),
            ("objectAtIndexedSubscript:", fetch_object_at as usize),
            ("containsObject:", fetch_contains as usize),
            ("indexOfObject:", fetch_index_of as usize),
            ("indexOfObject:inRange:", fetch_index_of_in_range as usize),
            ("firstObject", fetch_first as usize),
            ("lastObject", fetch_last as usize),
            ("objectsAtIndexes:", fetch_objects_at_indexes as usize),
            ("enumerateObjectsUsingBlock:", fetch_enumerate as usize),
            (
                "enumerateObjectsWithOptions:usingBlock:",
                fetch_enumerate_options as usize,
            ),
            (
                "enumerateObjectsAtIndexes:options:usingBlock:",
                fetch_enumerate_indexes as usize,
            ),
            ("countOfAssetsWithMediaType:", fetch_count_media_type as usize),
            ("dealloc", fetch_dealloc as usize),
        ],
    );

    let details = runtime::class_named("PHFetchResultChangeDetails");
    class_methods(
        details,
        &[(
            "changeDetailsFromFetchResult:toFetchResult:changedObjects:",
            details_from_results as usize,
        )],
    );
    methods(
        details,
        &[
            ("enumerateMovesWithBlock:", details_enumerate_moves as usize),
            ("dealloc", details_dealloc as usize),
        ],
    );

    let cloud_id = runtime::class_named("PHCloudIdentifier");
    methods(
        cloud_id,
        &[
            ("initWithStringValue:", cloud_id_init as usize),
            ("initWithArchivalStringValue:", cloud_id_init as usize),
        ],
    );
}

fn call_nsobject_dealloc(this: Id) {
    let selector = runtime::sel("dealloc");
    let implementation = {
        let mut state = runtime::lock();
        state.lookup(runtime::class_named("NSObject"), selector)
    };
    if let Some(function) = implementation {
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(function) };
        dealloc(this, selector);
    }
}

extern "C" fn fetch_dealloc(this: Id, _: Sel) {
    forget_result(this);
    call_nsobject_dealloc(this);
}

/// Lets go of what a fetch result holds.
pub(in crate::apple::media) fn forget_result(this: Id) {
    let removed = FETCH_ITEMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    if let Some(items) = removed {
        for item in items {
            if item != 0 {
                counted::release(item);
            }
        }
    }
}

extern "C" fn details_dealloc(this: Id, _: Sel) {
    forget_details(this);
    call_nsobject_dealloc(this);
}

/// Forgets the moves of a change's details.
pub(in crate::apple::media) fn forget_details(this: Id) {
    if let Some(table) = MOVE_PAIRS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&this);
    }
}

extern "C" fn cloud_id_init(this: Id, _: Sel, value: Id) -> Id {
    let text = if value != 0 { string::get(value) } else { String::new() };
    let parts: Vec<&str> = text.split('/').collect();
    let valid = parts.len() == 3
        && !parts[0].is_empty()
        && parts[0]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b'+' || byte == b'=')
        && !parts[1].is_empty()
        && parts[1].bytes().all(|byte| byte.is_ascii_digit())
        && !parts[2].is_empty()
        && parts[2].bytes().all(|byte| byte.is_ascii_digit());
    if !valid {
        counted::release(this);
        return 0;
    }
    property_set_object(this, "stringValue", value);
    this
}

/// Creates an autoreleased `PHFetchResult` backed by `items`.
pub(in crate::apple::media) fn make_fetch_result(items: Vec<Id>) -> Id {
    let object = counted::autorelease(runtime::alloc_instance(runtime::class_named("PHFetchResult")));
    let retained: Vec<Id> = items.into_iter().map(counted::retain).collect();
    FETCH_ITEMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, retained);
    object
}

/// Returns the stored objects of a `PHFetchResult` (or `NSArray`).
pub(super) fn fetch_items_of(object: Id) -> Vec<Id> {
    if object == 0 {
        return Vec::new();
    }
    if let Some(found) = FETCH_ITEMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&object).cloned())
    {
        return found;
    }
    collections::array_items(object)
}

/// Creates an autoreleased `PHObjectPlaceholder` with a generated UUID identifier.
pub(in crate::apple::media) fn make_placeholder() -> Id {
    let object = counted::autorelease(runtime::alloc_instance(runtime::class_named("PHObjectPlaceholder")));
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    let text = if uuid != 0 {
        runtime::send(uuid, "UUIDString", &[])
    } else {
        counted::autorelease(string::make("placeholder-0"))
    };
    property_set_object(object, "localIdentifier", text);
    object
}

/// Creates a `PHCloudIdentifierMapping` carrying an access-denied error.
pub(super) fn make_denied_cloud_mapping() -> Id {
    let object = counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "PHCloudIdentifierMapping",
    )));
    let error = counted::autorelease(extras::error(
        PHOTOS_ERROR_DOMAIN,
        ACCESS_USER_DENIED,
        "Access to photos was denied.",
    ));
    property_set_object(object, "error", error);
    object
}

/// Creates a `PHLocalIdentifierMapping` carrying an access-denied error.
pub(super) fn make_denied_local_mapping() -> Id {
    let object = counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "PHLocalIdentifierMapping",
    )));
    let error = counted::autorelease(extras::error(
        PHOTOS_ERROR_DOMAIN,
        ACCESS_USER_DENIED,
        "Access to photos was denied.",
    ));
    property_set_object(object, "error", error);
    object
}

extern "C" fn fetch_count(this: Id, _: Sel) -> usize {
    fetch_items_of(this).len()
}

extern "C" fn fetch_object_at(this: Id, _: Sel, index: usize) -> Id {
    fetch_items_of(this).get(index).copied().unwrap_or(0)
}

extern "C" fn fetch_contains(this: Id, _: Sel, target: Id) -> bool {
    fetch_items_of(this).contains(&target)
}

extern "C" fn fetch_index_of(this: Id, _: Sel, target: Id) -> usize {
    fetch_items_of(this)
        .iter()
        .position(|&item| item == target)
        .unwrap_or(usize::MAX)
}

extern "C" fn fetch_index_of_in_range(this: Id, _: Sel, target: Id, range: IndexRange) -> usize {
    let items = fetch_items_of(this);
    let end = range.location.saturating_add(range.length).min(items.len());
    for (offset, &item) in items.iter().enumerate().take(end).skip(range.location) {
        if item == target {
            return offset;
        }
    }
    usize::MAX
}

extern "C" fn fetch_first(this: Id, _: Sel) -> Id {
    fetch_items_of(this).first().copied().unwrap_or(0)
}

extern "C" fn fetch_last(this: Id, _: Sel) -> Id {
    fetch_items_of(this).last().copied().unwrap_or(0)
}

extern "C" fn fetch_objects_at_indexes(this: Id, _: Sel, index_set: Id) -> Id {
    let items = fetch_items_of(this);
    let mut picked = Vec::new();
    for (index, &item) in items.iter().enumerate() {
        if index_set != 0 && runtime::send(index_set, "containsIndex:", &[index]) & 0xFF != 0 {
            picked.push(item);
        }
    }
    counted::autorelease(collections::array_from(&picked))
}

fn run_enumeration(items: &[Id], block: usize) {
    if block == 0 {
        return;
    }
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize, Id, usize, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut stop = 0u8;
    for (index, &item) in items.iter().enumerate() {
        call(block, item, index, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn fetch_enumerate(this: Id, _: Sel, block: usize) {
    run_enumeration(&fetch_items_of(this), block);
}

extern "C" fn fetch_enumerate_options(this: Id, _: Sel, _options: usize, block: usize) {
    run_enumeration(&fetch_items_of(this), block);
}

extern "C" fn fetch_enumerate_indexes(this: Id, _: Sel, index_set: Id, _options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let items = fetch_items_of(this);
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize, Id, usize, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut stop = 0u8;
    for (index, &item) in items.iter().enumerate() {
        if index_set != 0 && runtime::send(index_set, "containsIndex:", &[index]) & 0xFF != 0 {
            call(block, item, index, &mut stop);
            if stop != 0 {
                break;
            }
        }
    }
}

extern "C" fn fetch_count_media_type(this: Id, _: Sel, media_type: isize) -> usize {
    fetch_items_of(this)
        .into_iter()
        .filter(|&item| property_get(item, "mediaType").unwrap_or(0) as isize == media_type)
        .count()
}

fn index_set_from(indices: &[usize]) -> Id {
    let set = runtime::send(runtime::class_named("NSMutableIndexSet"), "indexSet", &[]);
    for &index in indices {
        runtime::send(set, "addIndex:", &[index]);
    }
    set
}

extern "C" fn details_from_results(class: Class, _: Sel, from_result: Id, to_result: Id, changed_array: Id) -> Id {
    let before = fetch_items_of(from_result);
    let after = fetch_items_of(to_result);
    let changed_set: HashSet<Id> = if changed_array != 0 {
        collections::array_items(changed_array).into_iter().collect()
    } else {
        HashSet::new()
    };
    let after_set: HashSet<Id> = after.iter().copied().collect();
    let before_set: HashSet<Id> = before.iter().copied().collect();

    let mut removed_indexes = Vec::new();
    let mut removed_objects = Vec::new();
    for (index, &item) in before.iter().enumerate() {
        if !after_set.contains(&item) {
            removed_indexes.push(index);
            removed_objects.push(item);
        }
    }
    let mut inserted_indexes = Vec::new();
    let mut inserted_objects = Vec::new();
    let mut changed_indexes = Vec::new();
    let mut changed_objects = Vec::new();
    for (index, &item) in after.iter().enumerate() {
        if !before_set.contains(&item) {
            inserted_indexes.push(index);
            inserted_objects.push(item);
        } else if changed_set.contains(&item) {
            changed_indexes.push(index);
            changed_objects.push(item);
        }
    }
    let surviving_before: Vec<(usize, Id)> = before
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, item)| after_set.contains(item))
        .collect();
    let mut before_rank: HashMap<Id, (usize, usize)> = HashMap::new();
    for (rank, &(orig_before_index, item)) in surviving_before.iter().enumerate() {
        before_rank.entry(item).or_insert((rank, orig_before_index));
    }
    let surviving_after: Vec<(usize, usize, usize)> = after
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(orig_after_index, item)| {
            before_rank
                .get(&item)
                .map(|&(rank, orig_before_index)| (rank, orig_before_index, orig_after_index))
        })
        .collect();
    let stationary = longest_increasing_indices(&surviving_after);
    let mut moves = Vec::new();
    for (position, &(_, orig_before_index, orig_after_index)) in surviving_after.iter().enumerate() {
        if !stationary.contains(&position) {
            moves.push((orig_before_index, orig_after_index));
        }
    }

    let details = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(details, "fetchResultBeforeChanges", from_result);
    property_set_object(details, "fetchResultAfterChanges", to_result);
    property_set(details, "hasIncrementalChanges", 1);
    property_set(details, "hasMoves", u64::from(!moves.is_empty()));
    property_set_object(details, "removedIndexes", index_set_from(&removed_indexes));
    property_set_object(
        details,
        "removedObjects",
        counted::autorelease(collections::array_from(&removed_objects)),
    );
    property_set_object(details, "insertedIndexes", index_set_from(&inserted_indexes));
    property_set_object(
        details,
        "insertedObjects",
        counted::autorelease(collections::array_from(&inserted_objects)),
    );
    property_set_object(details, "changedIndexes", index_set_from(&changed_indexes));
    property_set_object(
        details,
        "changedObjects",
        counted::autorelease(collections::array_from(&changed_objects)),
    );
    if !moves.is_empty() {
        MOVE_PAIRS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(details, moves);
    }
    details
}

fn longest_increasing_indices(entries: &[(usize, usize, usize)]) -> HashSet<usize> {
    let count = entries.len();
    if count == 0 {
        return HashSet::new();
    }
    let mut tails: Vec<usize> = Vec::with_capacity(count);
    let mut previous = vec![usize::MAX; count];
    for (index, &(rank, _, _)) in entries.iter().enumerate() {
        let slot = tails.partition_point(|&tail_index| entries[tail_index].0 < rank);
        if slot > 0 {
            previous[index] = tails[slot - 1];
        }
        if slot == tails.len() {
            tails.push(index);
        } else {
            tails[slot] = index;
        }
    }
    let mut kept = HashSet::new();
    let mut cursor = tails.last().copied().unwrap_or(usize::MAX);
    while cursor != usize::MAX {
        kept.insert(cursor);
        cursor = previous[cursor];
    }
    kept
}

extern "C" fn details_enumerate_moves(this: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let pairs = MOVE_PAIRS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).cloned())
        .unwrap_or_default();
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize, usize, usize) = unsafe { std::mem::transmute(invoke) };
    for (from_index, to_index) in pairs {
        call(block, from_index, to_index);
    }
}
