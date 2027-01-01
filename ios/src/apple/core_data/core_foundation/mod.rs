//! CoreFoundation toll-free bridge over Foundation types, collections, URLs, run loops, and streams.
//!
//! Used by `crate::apple::register` at startup, `crate::apple::core_data::string` (character tables),
//! `crate::apple::media::web` (read/write stream hooks), and `crate::iphone_32bit::apple` (`CFRange`,
//! calendar/container helpers, and C ABI structs).
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: job submodules, companion tests, public re-exports, version/allocator
//! state, `register`, and shared allocator/message helpers.

mod arrays;
pub mod bags;
pub mod base_allocator;
pub mod binary_heaps;
mod bit_vector;
mod bundle_resources;
mod bundles;
pub mod calendars;
pub mod callbacks;
mod character_sets;
pub mod collections_bridge;
mod constants;
mod data_numbers;
pub mod dates;
pub mod dictionaries;
mod encodings;
mod errors_uuids;
mod extra_symbols;
pub(crate) mod file_security;
mod formatter_constants;
mod hashes_and_autorelease;
mod locales;
mod number_formatters;
mod places;
mod plugins;
pub mod ports;
mod preferences;
mod property_lists;
pub mod read_streams;
mod run_loop_control;
pub mod run_loop_observers;
pub mod run_loop_sources;
mod run_loop_timers;
pub mod sets;
mod socket_registry;
pub mod sockets;
pub mod stream_clients;
mod string_encodings;
mod string_tokenizer;
pub(super) mod string_transforms;
mod strings;
pub mod strings_extras;
mod strings_search;
mod time_zones;
pub mod trees;
mod url_bookmarks;
mod url_components;
mod url_constants;
mod url_resources;
mod urls;
pub mod write_streams;

#[cfg(feature = "own_tests")]
mod core_foundation_extras_tests;
#[cfg(feature = "own_tests")]
mod core_foundation_tests;

use std::sync::OnceLock;

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

pub use bags::is_raw_bag;
pub use base_allocator::CFAllocatorContext;
pub use binary_heaps::{is_raw_binary_heap, CFBinaryHeapCompareContext};
pub use calendars::{
    calendar_add_values, calendar_compose_values, calendar_decompose_values, calendar_difference_values,
};
pub use callbacks::{FiveFieldCallBacks, SixFieldCallBacks};
pub use collections_bridge::{number_get_value, CFRange};
pub use dates::{CFGregorianDate, CFGregorianUnits};
pub use dictionaries::{is_raw_dictionary_keys, is_raw_dictionary_values};
pub(crate) use encodings::WINDOWS_LATIN1_HIGH;
pub use encodings::{cf_encoding, cf_string_convert_encoding_to_ns as ns_number};
pub use ports::CFPortContext;
pub use read_streams::{CFStreamClientContext, CFStreamError};
pub(super) use run_loop_control::has_sources_or_timers_in;
pub use run_loop_observers::CFRunLoopObserverContext;
pub(super) use run_loop_observers::{tell_before_waiting, tell_observers, Activity};
pub use run_loop_sources::{CFRunLoopSourceContext, CFRunLoopTimerContext};
pub use sets::is_raw_set;
pub use sockets::{CFSocketContext, CFSocketSignature};
pub use string_encodings::name_of_encoding;
pub use trees::CFTreeContext;

/// CoreFoundation version number matching iOS 8.2 (the version reported by `UIDevice`).
const CF_VERSION: f64 = 1142.16;
/// Foundation version number matching iOS 8.2.
const FOUNDATION_VERSION: f64 = 1142.14;
/// Core Data version number of iOS 8 (`NSCoreDataVersionNumber_iOS_8_0` in the public header).
const CORE_DATA_VERSION: f64 = 519.0;

/// Named allocators besides `kCFAllocatorDefault` (`NULL`): Null, Malloc, and SystemDefault.
pub(super) static ALLOCATORS: OnceLock<[Id; 3]> = OnceLock::new();

/// Registers CoreFoundation C functions, allocators, version numbers, and string constants.
pub fn register(registry: &mut Registry) {
    let allocator_class = define_class("__NSCFAllocator", "NSObject", 8);
    let allocators = *ALLOCATORS.get_or_init(|| [(); 3].map(|_| runtime::alloc_instance(allocator_class)));
    for (name, object) in ["kCFAllocatorNull", "kCFAllocatorMalloc", "kCFAllocatorSystemDefault"]
        .into_iter()
        .zip(allocators)
    {
        registry.data(name, leak(object));
    }

    constants::register(registry);
    extra_symbols::register(registry);
    formatter_constants::register(registry);
    url_constants::register(registry);
    callbacks::register(registry);
    base_allocator::register(registry, allocator_class);
    encodings::register(registry);
    strings::register(registry);
    strings_extras::register(registry);
    string_encodings::register(registry);
    strings_search::register(registry);
    string_transforms::register(registry);
    string_tokenizer::register(registry);
    collections_bridge::register(registry);
    arrays::register(registry);
    data_numbers::register(registry);
    dictionaries::register(registry);
    bags::register(registry);
    sets::register(registry);
    trees::register(registry);
    binary_heaps::register(registry);
    character_sets::register(registry);
    bit_vector::register(registry);
    urls::register(registry);
    url_components::register(registry);
    url_resources::register(registry);
    url_bookmarks::register(registry);
    bundles::register(registry);
    bundle_resources::register(registry);
    plugins::register(registry);
    dates::register(registry);
    calendars::register(registry);
    time_zones::register(registry);
    locales::register(registry);
    number_formatters::register(registry);
    errors_uuids::register(registry);
    preferences::register(registry);
    property_lists::register(registry);
    run_loop_control::register(registry);
    run_loop_observers::register(registry);
    run_loop_sources::register(registry);
    ports::register(registry);
    file_security::register(registry);
    hashes_and_autorelease::register(registry);
    sockets::register(registry);
    socket_registry::register(registry);
    read_streams::register(registry);
    stream_clients::register(registry);
    write_streams::register(registry);

    registry.data("kCFCoreFoundationVersionNumber", leak(CF_VERSION));
    registry.data("NSFoundationVersionNumber", leak(FOUNDATION_VERSION));
    registry.data("NSCoreDataVersionNumber", leak(CORE_DATA_VERSION));
    registry.data("kCFNumberNaN", leak(collections::number_float(f64::NAN)));
    registry.data(
        "kCFNumberPositiveInfinity",
        leak(collections::number_float(f64::INFINITY)),
    );
    registry.data(
        "kCFNumberNegativeInfinity",
        leak(collections::number_float(f64::NEG_INFINITY)),
    );

    // Common run-loop modes shared between CoreFoundation and Foundation (`run_loop`).
    let common = leak(string::make("kCFRunLoopCommonModes"));
    registry.data("NSRunLoopCommonModes", common);
    registry.data("kCFRunLoopCommonModes", common);
    let currency_symbol = leak(string::make("kCFLocaleCurrencySymbolKey"));
    registry.data("NSLocaleCurrencySymbol", currency_symbol);
    registry.data("kCFLocaleCurrencySymbol", currency_symbol);
    registry.data(
        "NSURLAuthenticationMethodServerTrust",
        leak(string::make("NSURLAuthenticationMethodServerTrust")),
    );
    for (legacy_name, modern_name, identifier) in [
        ("NSGregorianCalendar", "NSCalendarIdentifierGregorian", "gregorian"),
        ("NSBuddhistCalendar", "NSCalendarIdentifierBuddhist", "buddhist"),
        ("NSChineseCalendar", "NSCalendarIdentifierChinese", "chinese"),
        ("NSHebrewCalendar", "NSCalendarIdentifierHebrew", "hebrew"),
        ("NSISO8601Calendar", "NSCalendarIdentifierISO8601", "iso8601"),
        ("NSIndianCalendar", "NSCalendarIdentifierIndian", "indian"),
        ("NSIslamicCalendar", "NSCalendarIdentifierIslamic", "islamic"),
        (
            "NSIslamicCivilCalendar",
            "NSCalendarIdentifierIslamicCivil",
            "islamic-civil",
        ),
        ("NSJapaneseCalendar", "NSCalendarIdentifierJapanese", "japanese"),
        ("NSPersianCalendar", "NSCalendarIdentifierPersian", "persian"),
        (
            "NSRepublicOfChinaCalendar",
            "NSCalendarIdentifierRepublicOfChina",
            "roc",
        ),
    ] {
        let value = leak(string::make(identifier));
        registry.data(legacy_name, value);
        registry.data(modern_name, value);
    }
}

/// Frees `pointer` as `CFAllocatorDeallocate` does; `kCFAllocatorNull` leaves it alone.
pub fn deallocate_with(allocator: Id, pointer: *mut u8) {
    base_allocator::cf_allocator_deallocate(allocator, pointer);
}

/// Reports whether a contents deallocator frees buffers with `malloc`'s `free`.
///
/// `kCFAllocatorDefault` (0), `kCFAllocatorMalloc`, `kCFAllocatorMallocZone`, and
/// `kCFAllocatorSystemDefault` free bytes; `kCFAllocatorNull` and unrecognized values leave
/// ownership with the caller.
pub(super) fn allocator_frees(deallocator: Id, function: &str) -> bool {
    let [null, malloc, system] = *ALLOCATORS.get().unwrap();
    let frees = deallocator == 0
        || deallocator == malloc
        || deallocator == system
        || base_allocator::is_malloc_zone_allocator(deallocator);
    if deallocator != null && !frees {
        crate::log!("{function}: deallocator {deallocator:#x} isn't an allocator; the bytes stay the caller's");
    }
    frees
}

/// Gives back `bytes` that were handed over and copied, the way `deallocator` frees them.
pub(super) fn give_back(bytes: *mut u8, deallocator: Id, function: &str) {
    if base_allocator::is_custom_allocator(deallocator) {
        deallocate_with(deallocator, bytes);
    } else if allocator_frees(deallocator, function) {
        data::game_free()(bytes);
    }
}

/// Sends a zero-argument Objective-C message and returns the raw word result (0 for `nil`).
pub(super) fn send_word(object: Id, selector: &str) -> usize {
    if object == 0 {
        return 0;
    }
    runtime::send(object, selector, &[])
}
