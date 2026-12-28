//! `NSMetadataQueryResultGroup`, `NSMetadataQueryAttributeValueTuple`, and extended query/version methods.
//!
//! Used by `super::register` after `super::cloud::register`. Implements grouped metadata query
//! results, attribute value counts, search-item evaluation, block enumeration, and extended
//! `NSFileVersion` properties and async nonlocal-version queries.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted,
//! done_blocks, object, properties}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: property keys, `register`, grouping and tuple builders, `NSMetadataQuery`
//! methods, group/tuple accessors, and `NSFileVersion` methods.

use std::collections::BTreeMap;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const INSTANCE_SIZE: usize = 8;
const ENUMERATION_REVERSE: usize = 1 << 1;

const GROUP_ATTRIBUTE_KEY: &str = "metadataGroupAttribute";
const GROUP_VALUE_KEY: &str = "metadataGroupValue";
const GROUP_RESULTS_KEY: &str = "metadataGroupResults";
const GROUP_SUBGROUPS_KEY: &str = "metadataGroupSubgroups";

const TUPLE_ATTRIBUTE_KEY: &str = "metadataTupleAttribute";
const TUPLE_VALUE_KEY: &str = "metadataTupleValue";
const TUPLE_COUNT_KEY: &str = "metadataTupleCount";

const QUERY_OPERATION_QUEUE_KEY: &str = "metadataQueryOperationQueue";
const QUERY_SEARCH_ITEMS_KEY: &str = "metadataQuerySearchItems";

/// Registers `NSMetadataQueryResultGroup`, `NSMetadataQueryAttributeValueTuple`, and extra
/// `NSMetadataQuery` and `NSFileVersion` methods.
pub(super) fn register() {
    let group = define_class("NSMetadataQueryResultGroup", "NSObject", INSTANCE_SIZE);
    methods(
        group,
        &[
            ("attribute", group_attribute as usize),
            ("value", group_value as usize),
            ("subgroups", group_subgroups as usize),
            ("resultCount", group_result_count as usize),
            ("resultAtIndex:", group_result_at_index as usize),
            ("results", group_results as usize),
        ],
    );

    let tuple = define_class("NSMetadataQueryAttributeValueTuple", "NSObject", INSTANCE_SIZE);
    methods(
        tuple,
        &[
            ("attribute", tuple_attribute as usize),
            ("value", tuple_value as usize),
            ("count", tuple_count as usize),
        ],
    );

    let query = runtime::class_named("NSMetadataQuery");
    if query != 0 {
        methods(
            query,
            &[
                ("operationQueue", query_operation_queue as usize),
                ("setOperationQueue:", query_set_operation_queue as usize),
                ("searchItems", query_search_items as usize),
                ("setSearchItems:", query_set_search_items as usize),
                ("enumerateResultsUsingBlock:", query_enumerate_results as usize),
                (
                    "enumerateResultsWithOptions:usingBlock:",
                    query_enumerate_results_with_options as usize,
                ),
                ("results", query_results as usize),
                ("resultCount", query_result_count as usize),
                ("resultAtIndex:", query_result_at_index as usize),
                ("indexOfResult:", query_index_of_result as usize),
                ("valueOfAttribute:forResultAtIndex:", query_value_of_attribute as usize),
                ("valueLists", query_value_lists as usize),
                ("groupedResults", query_grouped_results as usize),
            ],
        );
    }

    let version = runtime::class_named("NSFileVersion");
    if version != 0 {
        class_methods(
            version,
            &[(
                "getNonlocalVersionsOfItemAtURL:completionHandler:",
                version_get_nonlocal_versions as usize,
            )],
        );
        methods(
            version,
            &[
                ("hasLocalContents", version_has_local_contents as usize),
                ("hasThumbnail", version_has_thumbnail as usize),
                ("originatorNameComponents", version_originator_name as usize),
            ],
        );
    }
}

fn evaluated_results(query: Id) -> Vec<Id> {
    let items_array = property_get(query, QUERY_SEARCH_ITEMS_KEY).unwrap_or(0) as Id;
    if items_array == 0 {
        return Vec::new();
    }
    let mut items = collections::array_items(items_array);
    let predicate = runtime::send(query, "predicate", &[]);
    if predicate != 0 {
        items.retain(|&item| runtime::send(predicate, "evaluateWithObject:", &[item]) & 0xFF != 0);
    }
    let descriptors = runtime::send(query, "sortDescriptors", &[]);
    if descriptors != 0 && runtime::send(descriptors, "count", &[]) > 0 {
        let array = collections::array_from(&items);
        let sorted = runtime::send(array, "sortedArrayUsingDescriptors:", &[descriptors]);
        if sorted != 0 {
            items = collections::array_items(sorted);
        }
    }
    items
}

fn attribute_value_of(item: Id, attribute: Id) -> Id {
    if item == 0 || attribute == 0 {
        return 0;
    }
    if runtime::responds(item, "valueForAttribute:") {
        return runtime::send(item, "valueForAttribute:", &[attribute]);
    }
    if runtime::responds(item, "valueForKey:") {
        return runtime::send(item, "valueForKey:", &[attribute]);
    }
    0
}

fn make_tuple(attribute: Id, value: Id, count: usize) -> Id {
    let tuple = runtime::alloc_instance(runtime::class_named("NSMetadataQueryAttributeValueTuple"));
    property_set_object(tuple, TUPLE_ATTRIBUTE_KEY, attribute);
    property_set_object(tuple, TUPLE_VALUE_KEY, value);
    property_set(tuple, TUPLE_COUNT_KEY, count as u64);
    counted::autorelease(tuple)
}

fn build_groups(items: &[Id], attributes: &[Id]) -> Vec<Id> {
    let Some((&first_attribute, remaining)) = attributes.split_first() else {
        return Vec::new();
    };
    let mut buckets: BTreeMap<String, (Id, Vec<Id>)> = BTreeMap::new();
    for &item in items {
        let value = attribute_value_of(item, first_attribute);
        let key = if value == 0 {
            String::new()
        } else {
            string::describe(value)
        };
        buckets.entry(key).or_insert_with(|| (value, Vec::new())).1.push(item);
    }
    buckets
        .into_values()
        .map(|(value, group_items)| {
            let group = runtime::alloc_instance(runtime::class_named("NSMetadataQueryResultGroup"));
            property_set_object(group, GROUP_ATTRIBUTE_KEY, first_attribute);
            property_set_object(group, GROUP_VALUE_KEY, value);
            property_set_object(group, GROUP_RESULTS_KEY, collections::array_from(&group_items));
            if !remaining.is_empty() {
                let children = build_groups(&group_items, remaining);
                property_set_object(group, GROUP_SUBGROUPS_KEY, collections::array_from(&children));
            }
            counted::autorelease(group)
        })
        .collect()
}

// ----- NSMetadataQueryResultGroup -----

extern "C" fn group_attribute(this: Id, _: Sel) -> Id {
    property_get(this, GROUP_ATTRIBUTE_KEY).unwrap_or(0) as Id
}

extern "C" fn group_value(this: Id, _: Sel) -> Id {
    property_get(this, GROUP_VALUE_KEY).unwrap_or(0) as Id
}

extern "C" fn group_subgroups(this: Id, _: Sel) -> Id {
    property_get(this, GROUP_SUBGROUPS_KEY).unwrap_or(0) as Id
}

extern "C" fn group_results(this: Id, _: Sel) -> Id {
    let array = property_get(this, GROUP_RESULTS_KEY).unwrap_or(0) as Id;
    if array == 0 {
        collections::array_from(&[])
    } else {
        array
    }
}

extern "C" fn group_result_count(this: Id, _: Sel) -> usize {
    runtime::send(group_results(this, 0), "count", &[])
}

extern "C" fn group_result_at_index(this: Id, _: Sel, index: usize) -> Id {
    let array = group_results(this, 0);
    if index >= runtime::send(array, "count", &[]) {
        return 0;
    }
    runtime::send(array, "objectAtIndex:", &[index])
}

// ----- NSMetadataQueryAttributeValueTuple -----

extern "C" fn tuple_attribute(this: Id, _: Sel) -> Id {
    property_get(this, TUPLE_ATTRIBUTE_KEY).unwrap_or(0) as Id
}

extern "C" fn tuple_value(this: Id, _: Sel) -> Id {
    property_get(this, TUPLE_VALUE_KEY).unwrap_or(0) as Id
}

extern "C" fn tuple_count(this: Id, _: Sel) -> usize {
    property_get(this, TUPLE_COUNT_KEY).unwrap_or(0) as usize
}

// ----- NSMetadataQuery -----

extern "C" fn query_operation_queue(this: Id, _: Sel) -> Id {
    property_get(this, QUERY_OPERATION_QUEUE_KEY).unwrap_or(0) as Id
}

extern "C" fn query_set_operation_queue(this: Id, _: Sel, queue: Id) {
    property_set_object(this, QUERY_OPERATION_QUEUE_KEY, queue);
}

extern "C" fn query_search_items(this: Id, _: Sel) -> Id {
    property_get(this, QUERY_SEARCH_ITEMS_KEY).unwrap_or(0) as Id
}

extern "C" fn query_set_search_items(this: Id, _: Sel, items: Id) {
    let copied = if items == 0 {
        0
    } else {
        runtime::send(items, "copy", &[])
    };
    property_set_object(this, QUERY_SEARCH_ITEMS_KEY, copied);
    if copied != 0 {
        counted::release(copied);
    }
}

extern "C" fn query_results(this: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&evaluated_results(this)))
}

extern "C" fn query_result_count(this: Id, _: Sel) -> usize {
    evaluated_results(this).len()
}

extern "C" fn query_result_at_index(this: Id, _: Sel, index: usize) -> Id {
    evaluated_results(this).get(index).copied().unwrap_or(0)
}

extern "C" fn query_index_of_result(this: Id, _: Sel, target: Id) -> usize {
    evaluated_results(this)
        .iter()
        .position(|&item| item == target || runtime::send(item, "isEqual:", &[target]) & 0xFF != 0)
        .unwrap_or(usize::MAX)
}

extern "C" fn query_value_of_attribute(this: Id, _: Sel, attribute: Id, index: usize) -> Id {
    let items = evaluated_results(this);
    let Some(&item) = items.get(index) else {
        return 0;
    };
    attribute_value_of(item, attribute)
}

extern "C" fn query_value_lists(this: Id, _: Sel) -> Id {
    let attributes_array = runtime::send(this, "valueListAttributes", &[]);
    if attributes_array == 0 {
        return collections::dictionary_from(&[]);
    }
    let items = evaluated_results(this);
    let mut pairs = Vec::new();
    for attribute in collections::array_items(attributes_array) {
        let mut counts: BTreeMap<String, (Id, usize)> = BTreeMap::new();
        for &item in &items {
            let value = attribute_value_of(item, attribute);
            if value == 0 {
                continue;
            }
            let key = string::describe(value);
            let entry = counts.entry(key).or_insert((value, 0));
            entry.1 += 1;
        }
        let tuples: Vec<Id> = counts
            .into_values()
            .map(|(value, count)| make_tuple(attribute, value, count))
            .collect();
        pairs.push((attribute, collections::array_from(&tuples)));
    }
    counted::autorelease(collections::dictionary_from(&pairs))
}

extern "C" fn query_grouped_results(this: Id, _: Sel) -> Id {
    let attributes_array = runtime::send(this, "groupingAttributes", &[]);
    if attributes_array == 0 {
        return collections::array_from(&[]);
    }
    let attributes = collections::array_items(attributes_array);
    let items = evaluated_results(this);
    counted::autorelease(collections::array_from(&build_groups(&items, &attributes)))
}

extern "C" fn query_enumerate_results(this: Id, _: Sel, block: usize) {
    query_enumerate_results_with_options(this, 0, 0, block);
}

extern "C" fn query_enumerate_results_with_options(this: Id, _: Sel, options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let items = evaluated_results(this);
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut stop: u8 = 0;
    if options & ENUMERATION_REVERSE != 0 {
        for (index, &item) in items.iter().enumerate().rev() {
            invoke(block, item, index, &mut stop);
            if stop != 0 {
                break;
            }
        }
    } else {
        for (index, &item) in items.iter().enumerate() {
            invoke(block, item, index, &mut stop);
            if stop != 0 {
                break;
            }
        }
    }
}

// ----- NSFileVersion -----

extern "C" fn version_get_nonlocal_versions(_class: Class, _: Sel, _url: Id, handler: usize) {
    let empty = collections::array_from(&[]);
    counted::keep(empty);
    done_blocks::tell_words(handler, [empty, 0, 0], vec![empty]);
}

extern "C" fn version_has_local_contents(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn version_has_thumbnail(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn version_originator_name(_this: Id, _: Sel) -> Id {
    0
}
