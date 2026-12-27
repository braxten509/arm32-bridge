//! Foundation's plain C functions and string constants.
//!
//! Memory pages, ranges, variable bindings, the empty-collection symbols, and the names added after
//! iOS 6.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple_system::{libc, mach}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: constant table, `register`, page functions, `NSRange` functions, and
//! `_NSDictionaryOfVariableBindings`.

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::libc::variadic;
use crate::apple_system::mach::APPLE_PAGE_SIZE;
use crate::loader::symbols::{leak, Registry};
use crate::loader::varargs::Args;

/// `NSURLSessionTaskPriorityDefault`.
const DEFAULT_TASK_PRIORITY: f32 = 0.5;
/// `NSURLSessionTransferSizeUnknown`.
const TRANSFER_SIZE_UNKNOWN: i64 = -1;

/// Exported `NSString *` constants as `(symbol, Apple's text)`.
const STRING_CONSTANTS: [(&str, &str); 10] = [
    ("NSCalendarIdentifierCoptic", "coptic"),
    ("NSCalendarIdentifierEthiopicAmeteAlem", "ethiopic-amete-alem"),
    ("NSCalendarIdentifierEthiopicAmeteMihret", "ethiopic"),
    ("NSCalendarIdentifierIslamicTabular", "islamic-tbla"),
    ("NSCalendarIdentifierIslamicUmmAlQura", "islamic-umalqura"),
    ("NSPossessorMorphologyAttributeName", "NSPossessorMorphology"),
    ("NSProgressKindFile", "NSProgressKindFile"),
    (
        "NSStreamNetworkServiceTypeCallSignaling",
        "kCFStreamNetworkServiceTypeCallSignaling",
    ),
    (
        "NSURLSessionDownloadTaskResumeData",
        "NSURLSessionDownloadTaskResumeData",
    ),
    ("NSUserActivityTypeBrowsingWeb", "NSUserActivityTypeBrowsingWeb"),
];

variadic!(ios_dictionary_of_bindings, 2, ios_dictionary_of_bindings_impl);

/// Registers the constants, page and range functions, and the variable-binding builder.
pub(super) fn register(registry: &mut Registry) {
    for (name, text) in STRING_CONSTANTS {
        registry.data(name, leak(string::make(text)));
    }
    registry.data("NSURLSessionTaskPriorityDefault", leak(DEFAULT_TASK_PRIORITY));
    registry.data("NSURLSessionTransferSizeUnknown", leak(TRANSFER_SIZE_UNKNOWN));
    // Literal `@[]` and `@{}` load these variables holding the one empty object. In a newer
    // game's ready-made lists, the second names stand for the objects themselves.
    let (list, map) = (collections::array_from(&[]), collections::dictionary_from(&[]));
    registry.data("__NSArray0__", leak(list));
    registry.data("__NSDictionary0__", leak(map));
    registry.data("__NSArray0__struct", list);
    registry.data("__NSDictionary0__struct", map);

    registry.function("NSPageSize", page_size as usize);
    registry.function("NSRoundDownToMultipleOfPageSize", round_down_to_page as usize);
    registry.function("NSRoundUpToMultipleOfPageSize", round_up_to_page as usize);
    registry.function("NSCopyMemoryPages", copy_memory_pages as usize);
    registry.function("NSCopyObject", copy_object as usize);
    registry.function("NSIntersectionRange", intersection_range as usize);
    registry.function("NSUnionRange", union_range as usize);
    registry.function("_NSDictionaryOfVariableBindings", ios_dictionary_of_bindings as usize);
}

extern "C" fn page_size() -> usize {
    APPLE_PAGE_SIZE
}

extern "C" fn round_down_to_page(bytes: usize) -> usize {
    bytes & !(APPLE_PAGE_SIZE - 1)
}

extern "C" fn round_up_to_page(bytes: usize) -> usize {
    round_down_to_page(bytes.wrapping_add(APPLE_PAGE_SIZE - 1))
}

unsafe extern "C" fn copy_memory_pages(source: *const u8, destination: *mut u8, bytes: usize) {
    if !source.is_null() && !destination.is_null() {
        std::ptr::copy(source, destination, bytes);
    }
}

extern "C" fn copy_object(object: Id, extra_bytes: usize, _zone: usize) -> Id {
    if object == 0 {
        return 0;
    }
    let (class, base_size) = {
        let state = runtime::lock();
        let class = state.class_of(object);
        let size = state
            .classes
            .get(&class)
            .map_or(8, |record| record.instance_size.max(8));
        (class, size)
    };
    if class == 0 {
        return 0;
    }
    let aligned_base = match base_size.checked_add(7) {
        Some(value) => value & !7,
        None => return 0,
    };
    let Some(total) = aligned_base.checked_add(extra_bytes) else {
        return 0;
    };
    if total > isize::MAX as usize {
        return 0;
    }
    let allocated = runtime::allocate_instance(class, extra_bytes);
    if allocated != 0 {
        unsafe {
            std::ptr::copy_nonoverlapping(object as *const u8, allocated as *mut u8, base_size);
        }
    }
    allocated
}

extern "C" fn intersection_range(first: Range, second: Range) -> Range {
    let end = (first.location.wrapping_add(first.length)).min(second.location.wrapping_add(second.length));
    let start = first.location.max(second.location);
    if end < start {
        Range { location: 0, length: 0 }
    } else {
        Range {
            location: start,
            length: end - start,
        }
    }
}

extern "C" fn union_range(first: Range, second: Range) -> Range {
    let end = (first.location.wrapping_add(first.length)).max(second.location.wrapping_add(second.length));
    let start = first.location.min(second.location);
    Range {
        location: start,
        length: end.wrapping_sub(start),
    }
}

/// What `NSDictionaryOfVariableBindings(a, b)` expands to: the text `"a, b"`, then the values
/// (the first in a register, the others on the stack) and a closing nil.
#[no_mangle]
extern "C" fn ios_dictionary_of_bindings_impl(names: Id, first: Id, rest: *const u64) -> Id {
    let names = string::get(names);
    let mut arguments = Args::new(rest);
    let mut value = first;
    let mut pairs = Vec::new();
    for name in names.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        if value == 0 {
            collections::raise_named(
                "NSInvalidArgumentException",
                format!("NSDictionaryOfVariableBindings: the value of {name} is nil"),
            );
            return 0;
        }
        pairs.push((string::hand_out(name), value));
        value = arguments.next() as Id;
    }
    let made = collections::dictionary_from(&pairs);
    runtime::send(made, "autorelease", &[])
}
