//! CoreFoundation toll-free bridge over Foundation types, encodings, bit vectors, and constants.
//!
//! Used by `crate::apple::register` at startup, `crate::apple::core_data::string` (character tables),
//! and `crate::iphone_32bit::apple::core_foundation` (`CFRange`). Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: job submodules (`bit_vector`, `collections_bridge`, `encodings`,
//! `strings`), companion tests, public re-exports, version/allocator state, `register`, and
//! shared allocator/message helpers.

mod bit_vector;
mod collections_bridge;
mod encodings;
mod strings;

#[cfg(test)]
mod core_foundation_tests;

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

pub use collections_bridge::{number_get_value, CFRange};
pub use encodings::cf_encoding;
pub(crate) use encodings::{MAC_ROMAN_HIGH, WINDOWS_LATIN1_HIGH};

/// CoreFoundation version number matching iOS 8.2 (the version reported by `UIDevice`).
const CF_VERSION: f64 = 1142.16;
/// Foundation version number matching iOS 8.2.
const FOUNDATION_VERSION: f64 = 1142.14;

/// Named allocators besides `kCFAllocatorDefault` (`NULL`): Null, Malloc, and SystemDefault.
static ALLOCATORS: OnceLock<[Id; 3]> = OnceLock::new();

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

    encodings::register(registry);
    strings::register(registry);
    collections_bridge::register(registry);
    bit_vector::register(registry);

    registry.data("kCFCoreFoundationVersionNumber", leak(CF_VERSION));
    registry.data("NSFoundationVersionNumber", leak(FOUNDATION_VERSION));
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

/// Reports whether a contents deallocator frees buffers with `malloc`'s `free`.
///
/// `kCFAllocatorDefault` (0), `kCFAllocatorMalloc`, and `kCFAllocatorSystemDefault` free bytes;
/// `kCFAllocatorNull` and unrecognized values leave ownership with the caller.
pub(super) fn allocator_frees(deallocator: Id, function: &str) -> bool {
    let [null, malloc, system] = *ALLOCATORS.get().unwrap();
    let frees = deallocator == 0 || deallocator == malloc || deallocator == system;
    if deallocator != null && !frees {
        crate::log!("{function}: deallocator {deallocator:#x} isn't an allocator; the bytes stay the caller's");
    }
    frees
}

/// Sends a zero-argument Objective-C message and returns the raw word result (0 for `nil`).
pub(super) fn send_word(object: Id, selector: &str) -> usize {
    if object == 0 {
        return 0;
    }
    runtime::send(object, selector, &[])
}
