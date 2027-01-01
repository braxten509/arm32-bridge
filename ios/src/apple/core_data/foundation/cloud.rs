//! `NSFileVersion`, `NSMetadataQuery` and `NSMetadataItem`, and the registering of iCloud's local classes.
//!
//! Registered by `super::register` at startup. There is never another device, so a file has only its
//! current version and no conflicts. A query of the iCloud scopes gets its files from
//! `super::ubiquity_search`; other queries finish with no results.
//!
//! Uses `super::{key_value_store, notifications, ubiquity_search}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::services::extras`, `crate::apple::shared::{counted,
//! object, properties, stubs}`, `crate::apple_objects::runtime` and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: constants, `register`, `NSFileVersion` methods, and `NSMetadataQuery` and
//! `NSMetadataItem` methods.

use super::{key_value_store, notifications, ubiquity_search};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, stubs};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const FILE_ERROR_CODE: isize = 512;
const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;
const NOT_FOUND: usize = usize::MAX;

#[repr(C)]
struct FinishQueryBlock {
    header: BlockHeader,
    query: Id,
}

/// Registers `NSUbiquitousKeyValueStore`, `NSFileVersion`, `NSMetadataQuery`, and `NSMetadataItem`.
pub(super) fn register() {
    key_value_store::register();
    register_file_version();
    register_metadata_query();
}

fn register_file_version() {
    let version = define_class("NSFileVersion", "NSObject", 8);
    class_methods(
        version,
        &[
            ("currentVersionOfItemAtURL:", version_current as usize),
            ("otherVersionsOfItemAtURL:", version_empty_array as usize),
            ("unresolvedConflictVersionsOfItemAtURL:", version_empty_array as usize),
            (
                "versionOfItemAtURL:forPersistentIdentifier:",
                version_for_identifier as usize,
            ),
            (
                "addVersionOfItemAtURL:withContentsOfURL:options:error:",
                version_add_unavailable as usize,
            ),
            (
                "temporaryDirectoryURLForNewVersionOfItemAtURL:",
                version_temp_directory as usize,
            ),
            ("removeOtherVersionsOfItemAtURL:error:", version_remove_others as usize),
        ],
    );
    methods(
        version,
        &[
            ("URL", version_url as usize),
            ("localizedName", version_localized_name as usize),
            ("localizedNameOfSavingComputer", version_computer_name as usize),
            ("modificationDate", version_modification_date as usize),
            ("persistentIdentifier", version_persistent_identifier as usize),
            ("isConflict", stubs::return_false as usize),
            ("isResolved", version_is_resolved as usize),
            ("setResolved:", version_set_resolved as usize),
            ("isDiscardable", version_is_discardable as usize),
            ("setDiscardable:", version_set_discardable as usize),
            ("replaceItemAtURL:options:error:", version_replace_item as usize),
            ("removeAndReturnError:", version_remove_self as usize),
        ],
    );
}

fn register_metadata_query() {
    let query = define_class("NSMetadataQuery", "NSObject", 8);
    methods(
        query,
        &[
            ("init", query_init as usize),
            ("delegate", query_delegate as usize),
            ("setDelegate:", query_set_delegate as usize),
            ("predicate", query_predicate as usize),
            ("setPredicate:", query_set_predicate as usize),
            ("sortDescriptors", query_sort_descriptors as usize),
            ("setSortDescriptors:", query_set_sort_descriptors as usize),
            ("valueListAttributes", query_value_list_attributes as usize),
            ("setValueListAttributes:", query_set_value_list_attributes as usize),
            ("groupingAttributes", query_grouping_attributes as usize),
            ("setGroupingAttributes:", query_set_grouping_attributes as usize),
            ("notificationBatchingInterval", query_batching_interval as usize),
            ("setNotificationBatchingInterval:", query_set_batching_interval as usize),
            ("searchScopes", query_search_scopes as usize),
            ("setSearchScopes:", query_set_search_scopes as usize),
            ("startQuery", query_start as usize),
            ("stopQuery", query_stop as usize),
            ("isStarted", query_is_started as usize),
            ("isGathering", query_is_gathering as usize),
            ("isStopped", query_is_stopped as usize),
            ("resultCount", query_result_count as usize),
            ("resultAtIndex:", query_result_at_index as usize),
            ("results", query_empty_array as usize),
            ("indexOfResult:", query_index_of_result as usize),
            ("valueOfAttribute:forResultAtIndex:", query_value_of_attribute as usize),
            ("valueLists", query_empty_dictionary as usize),
            ("groupedResults", query_empty_array as usize),
        ],
    );

    let item = define_class("NSMetadataItem", "NSObject", 8);
    methods(
        item,
        &[
            ("valueForAttribute:", item_value_for_attribute as usize),
            ("valuesForAttributes:", item_values_for_attributes as usize),
            ("attributes", item_attributes as usize),
        ],
    );
}

extern "C" fn version_current(class: Class, _: Sel, url: Id) -> Id {
    if url == 0 || runtime::send(url, "isFileURL", &[]) & 0xFF == 0 {
        return 0;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    if !std::path::Path::new(&path).exists() {
        return 0;
    }
    let version = runtime::alloc_instance(class);
    property_set_object(version, "url", url);
    property_set(version, "resolved", 1);
    counted::autorelease(version)
}

extern "C" fn version_empty_array(_: Class, _: Sel, _url: Id) -> Id {
    collections::array_from(&[])
}

extern "C" fn version_for_identifier(_: Class, _: Sel, _url: Id, _identifier: Id) -> Id {
    0
}

extern "C" fn version_add_unavailable(
    _: Class,
    _: Sel,
    _url: Id,
    _contents_url: Id,
    _options: usize,
    error_out: *mut Id,
) -> Id {
    if !error_out.is_null() {
        unsafe {
            *error_out = extras::error_autoreleased(
                "NSCocoaErrorDomain",
                FILE_ERROR_CODE,
                "file versions are unavailable offline",
            );
        }
    }
    0
}

extern "C" fn version_temp_directory(_: Class, _: Sel, _url: Id) -> Id {
    let folder = std::env::temp_dir().to_string_lossy().into_owned();
    runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&folder)],
    )
}

extern "C" fn version_remove_others(_: Class, _: Sel, _url: Id, _error_out: *mut Id) -> bool {
    true
}

extern "C" fn version_url(this: Id, _: Sel) -> Id {
    property_get(this, "url").unwrap_or(0) as Id
}

extern "C" fn version_localized_name(this: Id, _: Sel) -> Id {
    let url = version_url(this, 0);
    if url == 0 {
        0
    } else {
        runtime::send(url, "lastPathComponent", &[])
    }
}

extern "C" fn version_computer_name(_this: Id, _: Sel) -> Id {
    string::make("iPhone")
}

extern "C" fn version_modification_date(this: Id, _: Sel) -> Id {
    let url = version_url(this, 0);
    if url == 0 {
        return 0;
    }
    let mut date: Id = 0;
    let ok = runtime::send(
        url,
        "getResourceValue:forKey:error:",
        &[
            (&mut date as *mut Id) as usize,
            string::make("NSURLContentModificationDateKey"),
            0,
        ],
    );
    if ok & 0xFF != 0 {
        date
    } else {
        0
    }
}

extern "C" fn version_persistent_identifier(this: Id, _: Sel) -> Id {
    let url = version_url(this, 0);
    if url == 0 {
        string::make("current")
    } else {
        runtime::send(url, "absoluteString", &[])
    }
}

extern "C" fn version_is_resolved(this: Id, _: Sel) -> bool {
    property_get(this, "resolved").unwrap_or(1) != 0
}

extern "C" fn version_set_resolved(this: Id, _: Sel, flag: u8) {
    property_set(this, "resolved", u64::from(flag != 0));
}

extern "C" fn version_is_discardable(this: Id, _: Sel) -> bool {
    property_get(this, "discardable").unwrap_or(0) != 0
}

extern "C" fn version_set_discardable(this: Id, _: Sel, flag: u8) {
    property_set(this, "discardable", u64::from(flag != 0));
}

extern "C" fn version_replace_item(this: Id, _: Sel, destination: Id, _options: usize, error_out: *mut Id) -> Id {
    let source = version_url(this, 0);
    if source == 0 || destination == 0 {
        return 0;
    }
    let source_path = string::get(runtime::send(source, "path", &[]));
    let destination_path = string::get(runtime::send(destination, "path", &[]));
    if source_path == destination_path {
        return destination;
    }
    match std::fs::copy(&source_path, &destination_path) {
        Ok(_) => destination,
        Err(io_error) => {
            if !error_out.is_null() {
                unsafe {
                    *error_out =
                        extras::error_autoreleased("NSCocoaErrorDomain", FILE_ERROR_CODE, &io_error.to_string());
                }
            }
            0
        }
    }
}

extern "C" fn version_remove_self(_this: Id, _: Sel, _error_out: *mut Id) -> bool {
    true
}

extern "C" fn query_init(this: Id, _: Sel) -> Id {
    property_set(this, "mq.interval", 1.0f64.to_bits());
    property_set(this, "mq.stopped", 1);
    this
}

extern "C" fn query_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "mq.delegate").unwrap_or(0) as Id
}

extern "C" fn query_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "mq.delegate", delegate as u64);
}

extern "C" fn query_predicate(this: Id, _: Sel) -> Id {
    property_get(this, "mq.predicate").unwrap_or(0) as Id
}

extern "C" fn query_set_predicate(this: Id, _: Sel, value: Id) {
    property_set_object(this, "mq.predicate", value);
}

extern "C" fn query_sort_descriptors(this: Id, _: Sel) -> Id {
    property_get(this, "mq.sort").unwrap_or(0) as Id
}

extern "C" fn query_set_sort_descriptors(this: Id, _: Sel, value: Id) {
    property_set_object(this, "mq.sort", value);
}

extern "C" fn query_value_list_attributes(this: Id, _: Sel) -> Id {
    property_get(this, "mq.valueAttrs").unwrap_or(0) as Id
}

extern "C" fn query_set_value_list_attributes(this: Id, _: Sel, value: Id) {
    property_set_object(this, "mq.valueAttrs", value);
}

extern "C" fn query_grouping_attributes(this: Id, _: Sel) -> Id {
    property_get(this, "mq.groupAttrs").unwrap_or(0) as Id
}

extern "C" fn query_set_grouping_attributes(this: Id, _: Sel, value: Id) {
    property_set_object(this, "mq.groupAttrs", value);
}

extern "C" fn query_batching_interval(this: Id, _: Sel) -> f64 {
    property_get(this, "mq.interval").map_or(1.0, f64::from_bits)
}

extern "C" fn query_set_batching_interval(this: Id, _: Sel, interval: f64) {
    property_set(this, "mq.interval", interval.to_bits());
}

extern "C" fn query_search_scopes(this: Id, _: Sel) -> Id {
    property_get(this, "mq.scopes").unwrap_or(0) as Id
}

extern "C" fn query_set_search_scopes(this: Id, _: Sel, value: Id) {
    property_set_object(this, "mq.scopes", value);
}

extern "C" fn invoke_finish_query(block: *mut FinishQueryBlock) {
    let boxed = unsafe { Box::from_raw(block) };
    let query = boxed.query;
    if property_get(query, "mq.stopped").unwrap_or(0) == 0 {
        ubiquity_search::gather(query);
        property_set(query, "mq.gathering", 0);
        notifications::post("NSMetadataQueryDidFinishGatheringNotification", query, 0);
    }
    counted::release(query);
}

/// A query already running does not start again, and one needs a predicate.
extern "C" fn query_start(this: Id, _: Sel) -> bool {
    let running = property_get(this, "mq.stopped").unwrap_or(1) == 0;
    if running || query_predicate(this, 0) == 0 {
        return false;
    }
    property_set(this, "mq.started", 1);
    property_set(this, "mq.gathering", 1);
    property_set(this, "mq.stopped", 0);
    notifications::post("NSMetadataQueryDidStartGatheringNotification", this, 0);
    counted::keep(this);
    let block = Box::into_raw(Box::new(FinishQueryBlock {
        header: BlockHeader {
            isa: crate::apple_system::mach::global_block_class(),
            flags: GLOBAL_BLOCK_FLAG,
            reserved: 0,
            invoke: invoke_finish_query as usize,
            descriptor: std::ptr::null(),
        },
        query: this,
    }));
    run_loop::post(run_loop::Work::Block(block as usize));
    true
}

extern "C" fn query_stop(this: Id, _: Sel) {
    ubiquity_search::stop(this);
    property_set(this, "mq.gathering", 0);
    property_set(this, "mq.stopped", 1);
}

extern "C" fn query_is_started(this: Id, _: Sel) -> bool {
    property_get(this, "mq.started").unwrap_or(0) != 0
}

extern "C" fn query_is_gathering(this: Id, _: Sel) -> bool {
    property_get(this, "mq.gathering").unwrap_or(0) != 0
}

extern "C" fn query_is_stopped(this: Id, _: Sel) -> bool {
    property_get(this, "mq.stopped").unwrap_or(1) != 0
}

extern "C" fn query_result_count(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn query_result_at_index(_this: Id, _: Sel, _index: usize) -> Id {
    0
}

extern "C" fn query_empty_array(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}

extern "C" fn query_index_of_result(_this: Id, _: Sel, _item: Id) -> usize {
    NOT_FOUND
}

extern "C" fn query_value_of_attribute(_this: Id, _: Sel, _attribute: Id, _index: usize) -> Id {
    0
}

extern "C" fn query_empty_dictionary(_this: Id, _: Sel) -> Id {
    collections::dictionary_from(&[])
}

extern "C" fn item_value_for_attribute(this: Id, _: Sel, key: Id) -> Id {
    let map = property_get(this, "mi.values").unwrap_or(0) as Id;
    if map == 0 || key == 0 {
        0
    } else {
        collections::dictionary_get(map, key)
    }
}

extern "C" fn item_values_for_attributes(this: Id, _: Sel, keys: Id) -> Id {
    let mut pairs = Vec::new();
    for key in collections::array_items(keys) {
        let value = item_value_for_attribute(this, 0, key);
        if value != 0 {
            pairs.push((key, value));
        }
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn item_attributes(this: Id, _: Sel) -> Id {
    let map = property_get(this, "mi.values").unwrap_or(0) as Id;
    if map == 0 {
        collections::array_from(&[])
    } else {
        runtime::send(map, "allKeys", &[])
    }
}
