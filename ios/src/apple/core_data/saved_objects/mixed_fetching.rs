//! Mixed-store fetch execution merging built-in, atomic, and `NSIncrementalStore` results.
//!
//! Used by `super::fetching`. Uses `super::{contexts, custom_store_work, fetching, names,
//! objects, shapes, state}`, `core_data::{collections, predicate}`, `shared::counted`, and
//! `apple_objects::runtime`.
//!
//! Selects matching stores by configuration and `affectedStores`, merges built-in and incremental
//! results without duplicates, then applies sort descriptors, fetch offset, and fetch limit.
//!
//! Main parts, in order: constants and `answer_with_incremental`.

use std::collections::HashSet;

use super::fetching::{
    array, dictionaries_from_keys, entity_of, flag, limited, list, matching, whole, Search, COUNT, DICTIONARIES, NAMES,
};
use super::objects::{key_of_either, object_for};
use super::shapes::shape_of;
use super::state::{state, Key};
use super::{contexts, custom_store_work, names};
use crate::apple::core_data::collections;
use crate::apple::core_data::predicate::sorted_by;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// Fast-path check for incremental stores; returns `Ok(None)` when the coordinator has none.
pub(super) fn answer_if_incremental(context: Id, request: Id) -> Result<Option<Id>, Id> {
    let coordinator = contexts::coordinator_of(context);
    let has_incremental = state()
        .coordinators
        .get(&coordinator)
        .is_some_and(|known| known.incremental_store_count > 0);
    if !has_incremental {
        return Ok(None);
    }
    answer_with_incremental(context, coordinator, request)
}

/// Counts results across mixed built-in, atomic, and incremental stores when incremental stores apply.
pub(super) fn count_if_incremental(context: Id, request: Id) -> Result<Option<usize>, Id> {
    let coordinator = contexts::coordinator_of(context);
    let has_incremental = state()
        .coordinators
        .get(&coordinator)
        .is_some_and(|known| known.incremental_store_count > 0);
    if !has_incremental {
        return Ok(None);
    }
    let copy = counted::autorelease(runtime::send(request, "copy", &[]));
    runtime::send(copy, "setResultType:", &[COUNT]);
    let Some(result) = answer_with_incremental(context, coordinator, copy)? else {
        return Ok(None);
    };
    let count = collections::array_items(result)
        .first()
        .map_or(0, |&number| collections::number_as_i64(number).max(0) as usize);
    Ok(Some(count))
}

/// Executes a fetch when the coordinator has incremental stores, merging built-in, atomic, and incremental results.
fn answer_with_incremental(context: Id, coordinator: Id, request: Id) -> Result<Option<Id>, Id> {
    let entity = entity_of(request, context);
    if entity == 0 {
        return Ok(None);
    }
    let (model, place) = shape_of(entity);
    let shape = &model.shapes[place];
    let only_itself = [place];
    let kin = if flag(request, "includesSubentities") {
        &shape.kin[..]
    } else {
        &only_itself
    };
    let affected = list(request, "affectedStores");
    let incremental = custom_store_work::incremental_stores_for(coordinator, kin, &affected);
    if incremental.is_empty() {
        return Ok(None);
    }
    let builtin_keys = matching(context, request)?;
    let original_offset = whole(request, "fetchOffset");
    let original_limit = whole(request, "fetchLimit");
    if original_offset != 0 || original_limit != 0 {
        runtime::send(request, "setFetchOffset:", &[0]);
        runtime::send(request, "setFetchLimit:", &[0]);
    }
    let _search = Search::begin();
    let queried = custom_store_work::query_incremental_stores(context, request, &incremental);
    if original_offset != 0 || original_limit != 0 {
        runtime::send(request, "setFetchOffset:", &[original_offset]);
        runtime::send(request, "setFetchLimit:", &[original_limit]);
    }
    let (incremental_items, incremental_count) = queried?;
    let result_type = whole(request, "resultType");
    if result_type == COUNT {
        let mut total = (incremental_count.max(0) as usize).saturating_add(builtin_keys.len());
        total = total.saturating_sub(original_offset);
        if original_limit > 0 {
            total = total.min(original_limit);
        }
        return Ok(Some(array(&[collections::number_int(total as i64)])));
    }
    if result_type == DICTIONARIES {
        let mut merged = incremental_items;
        let builtin_dictionaries = dictionaries_from_keys(context, request, builtin_keys);
        merged.extend(builtin_dictionaries);
        let sorting = runtime::send(request, "sortDescriptors", &[]);
        if sorting != 0 && merged.len() > 1 {
            merged = sorted_by(merged, sorting);
        }
        return Ok(Some(array(&limited(merged, request))));
    }
    let includes_pending = flag(request, "includesPendingChanges");
    let deleted: HashSet<Key> = if includes_pending {
        let table = state();
        table
            .touched(context, |held| held.deleted)
            .into_iter()
            .filter_map(|object| table.objects.get(&object).map(|held| held.key))
            .collect()
    } else {
        HashSet::new()
    };
    let mut seen_keys: HashSet<Key> = HashSet::new();
    let mut merged_objects: Vec<Id> = Vec::with_capacity(incremental_items.len() + builtin_keys.len());
    for item in incremental_items {
        let key = key_of_either(item);
        if key != 0 && (deleted.contains(&key) || !seen_keys.insert(key)) {
            continue;
        }
        let object = if result_type == NAMES && key != 0 {
            object_for(context, key)
        } else {
            item
        };
        if object != 0 {
            merged_objects.push(object);
        }
    }
    for key in builtin_keys {
        if deleted.contains(&key) || !seen_keys.insert(key) {
            continue;
        }
        let object = object_for(context, key);
        if object != 0 {
            merged_objects.push(object);
        }
    }
    let sorting = runtime::send(request, "sortDescriptors", &[]);
    if sorting != 0 && merged_objects.len() > 1 {
        merged_objects = sorted_by(merged_objects, sorting);
    }
    merged_objects = limited(merged_objects, request);
    if result_type == NAMES {
        let ids: Vec<Id> = merged_objects
            .into_iter()
            .map(|object| names::name_of(key_of_either(object)))
            .filter(|&id| id != 0)
            .collect();
        return Ok(Some(array(&ids)));
    }
    if flag(request, "shouldRefreshRefetchedObjects") {
        for &object in &merged_objects {
            contexts::refresh(object, true);
        }
    }
    Ok(Some(array(&merged_objects)))
}
