//! Swift 5 generic struct/enum and singleton metadata instantiation.
//!
//! Used by `super::register` to implement `swift_getGenericMetadata`, `swift_getSingletonMetadata`,
//! and `swift_allocateGenericValueMetadata`. Generic classes and resilient superclasses are not
//! handled; `swift_allocateGenericClassMetadata` stays unregistered so the trap names it.
//!
//! Uses `super` ABI helpers, `crate::loader::{report, symbols}`, and `rustc_hash`.
//!
//! Main parts, in order: descriptor offsets, the build-once cache, registration, the metadata
//! entry points, and private instantiation from descriptors and patterns.

use std::sync::{Condvar, Mutex};

use rustc_hash::FxHashMap as HashMap;

use crate::loader::report;
use crate::loader::symbols::Registry;

use super::{
    guest_allocate_zeroed, resolve_indirectable_pointer, resolve_relative_pointer, Metadata, MetadataResponse,
    METADATA_VALUE_WITNESS_OFFSET, MINIMUM_ALIGNMENT_MASK, POINTER_SIZE, VALUE_DESCRIPTOR_OFFSET,
    VWT_HAS_ENUM_WITNESSES,
};

/// Low five bits of a context descriptor's flags: its kind.
const DESCRIPTOR_KIND_MASK: u32 = 0x1F;
const DESCRIPTOR_KIND_CLASS: u32 = 16;
/// Bit 7 in `ContextDescriptorFlags`: descriptor carries a generic header.
const DESCRIPTOR_FLAG_GENERIC: u32 = 1 << 7;
/// Class-specific descriptor flag: the superclass is resilient.
const CLASS_HAS_RESILIENT_SUPERCLASS: u32 = 1 << 29;
/// Size of the fixed part of a struct or enum descriptor.
const VALUE_DESCRIPTOR_SIZE: usize = 28;
/// Size of the fixed part of a class descriptor.
const CLASS_DESCRIPTOR_SIZE: usize = 44;
/// Offsets inside a `TypeGenericContextDescriptorHeader`.
const GENERIC_DEFAULT_PATTERN_OFFSET: usize = 4;
const GENERIC_KEY_ARGUMENTS_OFFSET: usize = 12;
/// Offsets inside a generic value metadata pattern.
const PATTERN_COMPLETION_OFFSET: usize = 4;
const PATTERN_FLAGS_OFFSET: usize = 8;
const PATTERN_VALUE_WITNESSES_OFFSET: usize = 12;
const PATTERN_EXTRA_DATA_OFFSET: usize = 16;
const PATTERN_HAS_EXTRA_DATA: u32 = 1;
/// The metadata kind sits in the top bits of a value pattern's flags.
const PATTERN_METADATA_KIND_SHIFT: u32 = 21;
/// Words before the address point: a layout-string slot and the value witness table.
const HEADER_WORDS: usize = 2;
/// Words of every value metadata: kind and descriptor.
const VALUE_METADATA_WORDS: usize = 2;
const WITNESS_TABLE_WORDS: usize = 11;
const ENUM_WITNESS_TABLE_WORDS: usize = 14;
/// Words of scratch space handed to a completion function.
const COMPLETION_CONTEXT_WORDS: usize = 4;

/// One type being built or already built.
#[derive(Clone, Copy)]
enum Entry {
    /// Allocated by `owner`, which is still filling it in.
    Building {
        owner: libc::pthread_t,
        value: usize,
    },
    Ready(usize),
}

/// A type is named by its descriptor and generic arguments.
type Key = (usize, Vec<usize>);

struct Cache {
    entries: Mutex<Option<HashMap<Key, Entry>>>,
    finished: Condvar,
}

static CACHE: Cache = Cache {
    entries: Mutex::new(None),
    finished: Condvar::new(),
};

/// Registers generic and singleton instantiation and the metadata state queries.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_getGenericMetadata", get_generic_metadata as usize);
    registry.function(
        "swift_getCanonicalSpecializedMetadata",
        get_canonical_specialized_metadata as usize,
    );
    registry.function(
        "swift_getCanonicalPrespecializedGenericMetadata",
        get_canonical_prespecialized_generic_metadata as usize,
    );
    registry.function("swift_getSingletonMetadata", get_singleton_metadata as usize);
    registry.function(
        "swift_allocateGenericValueMetadata",
        allocate_generic_value_metadata as usize,
    );
    registry.function("swift_checkMetadataState", check_metadata_state as usize);
}

// ----- Private C-ABI entry points -----

extern "C" fn get_generic_metadata(_request: usize, arguments: *const usize, description: usize) -> MetadataResponse {
    if description == 0 {
        return MetadataResponse::complete(std::ptr::null());
    }
    let header = generic_header(description);
    let key_count = unsafe { *((header + GENERIC_KEY_ARGUMENTS_OFFSET) as *const u16) } as usize;
    let key_arguments = (0..key_count).map(|index| unsafe { *arguments.add(index) }).collect();
    let value = build_once((description, key_arguments), |publish| {
        let pattern = unsafe { resolve_relative_pointer(header + GENERIC_DEFAULT_PATTERN_OFFSET) };
        let instantiation = unsafe { resolve_relative_pointer(pattern) };
        if instantiation == 0 {
            crate::log!("STOP: generic Swift type at {description:#x} has no instantiation function");
            report::finish(1);
        }
        let instantiate: extern "C" fn(usize, *const usize, usize) -> usize =
            unsafe { std::mem::transmute(instantiation) };
        let metadata = instantiate(description, arguments, pattern);
        // Visible before completion: a type may mention itself while being completed.
        publish(metadata);
        let completion = unsafe { resolve_relative_pointer(pattern + PATTERN_COMPLETION_OFFSET) };
        complete_metadata(completion, metadata, pattern);
        metadata
    });
    MetadataResponse::complete(value as *const Metadata)
}

extern "C" fn get_canonical_specialized_metadata(
    _request: usize,
    candidate: *const Metadata,
    cache_pointer: *mut *const Metadata,
) -> MetadataResponse {
    let mut value = candidate;
    if !cache_pointer.is_null() {
        let cached = unsafe { *cache_pointer };
        if cached.is_null() {
            unsafe { *cache_pointer = candidate };
        } else {
            value = cached;
        }
    }
    MetadataResponse::complete(value)
}

/// The fourth argument is a once-token for prespecialized records, not a result cache.
extern "C" fn get_canonical_prespecialized_generic_metadata(
    request: usize,
    arguments: *const usize,
    description: usize,
    _once_token: *mut usize,
) -> MetadataResponse {
    get_generic_metadata(request, arguments, description)
}

/// Finishes the metadata of a non-generic type whose layout is only known at run time.
extern "C" fn get_singleton_metadata(_request: usize, description: usize) -> MetadataResponse {
    if description == 0 {
        return MetadataResponse::complete(std::ptr::null());
    }
    let value = build_once((description, Vec::new()), |publish| {
        let flags = unsafe { *(description as *const u32) };
        let is_class = flags & DESCRIPTOR_KIND_MASK == DESCRIPTOR_KIND_CLASS;
        if flags & DESCRIPTOR_FLAG_GENERIC != 0 || (is_class && flags & CLASS_HAS_RESILIENT_SUPERCLASS != 0) {
            crate::log!("STOP: Swift singleton metadata at {description:#x} needs generic or resilient class support");
            report::finish(1);
        }
        let record = description + fixed_descriptor_size(flags);
        let metadata = unsafe { resolve_relative_pointer(record + 4) };
        publish(metadata);
        let completion = unsafe { resolve_relative_pointer(record + 8) };
        complete_metadata(completion, metadata, 0);
        metadata
    });
    MetadataResponse::complete(value as *const Metadata)
}

/// Allocates a generic struct's or enum's metadata from its pattern and installs its arguments.
extern "C" fn allocate_generic_value_metadata(
    description: usize,
    arguments: *const usize,
    pattern: usize,
    extra_data_size: usize,
) -> *mut Metadata {
    let header = generic_header(description);
    let key_count = unsafe { *((header + GENERIC_KEY_ARGUMENTS_OFFSET) as *const u16) } as usize;
    let extra_words = extra_data_size.div_ceil(POINTER_SIZE).max(key_count);
    let words = HEADER_WORDS + VALUE_METADATA_WORDS + extra_words;
    let base = guest_allocate_zeroed(words * POINTER_SIZE, MINIMUM_ALIGNMENT_MASK) as *mut usize;
    if base.is_null() {
        return std::ptr::null_mut();
    }
    let metadata = unsafe { base.add(HEADER_WORDS) };
    let flags = unsafe { *((pattern + PATTERN_FLAGS_OFFSET) as *const u32) };
    unsafe {
        let extra = metadata.add(VALUE_METADATA_WORDS);
        if flags & PATTERN_HAS_EXTRA_DATA != 0 {
            let partial = pattern + PATTERN_EXTRA_DATA_OFFSET;
            let source = resolve_relative_pointer(partial) as *const usize;
            let offset = usize::from(*((partial + 4) as *const u16));
            let size = usize::from(*((partial + 6) as *const u16));
            if offset + size <= extra_words {
                std::ptr::copy_nonoverlapping(source, extra.add(offset), size);
            }
        }
        *metadata = (flags >> PATTERN_METADATA_KIND_SHIFT) as usize;
        *metadata.byte_add(VALUE_DESCRIPTOR_OFFSET) = description;
        for index in 0..key_count {
            *extra.add(index) = *arguments.add(index);
        }
        *metadata.byte_offset(METADATA_VALUE_WITNESS_OFFSET) = copy_value_witnesses(pattern);
    }
    metadata as *mut Metadata
}

extern "C" fn check_metadata_state(_request: usize, type_metadata: *const Metadata) -> MetadataResponse {
    MetadataResponse::complete(type_metadata)
}

// ----- Private helpers -----

fn fixed_descriptor_size(flags: u32) -> usize {
    if flags & DESCRIPTOR_KIND_MASK == DESCRIPTOR_KIND_CLASS {
        CLASS_DESCRIPTOR_SIZE
    } else {
        VALUE_DESCRIPTOR_SIZE
    }
}

/// The generic header that follows a generic type descriptor's fixed fields.
fn generic_header(description: usize) -> usize {
    description + fixed_descriptor_size(unsafe { *(description as *const u32) })
}

/// A writable copy of the pattern's value witness table, for the layout initializers.
fn copy_value_witnesses(pattern: usize) -> usize {
    let source = unsafe { resolve_indirectable_pointer(pattern + PATTERN_VALUE_WITNESSES_OFFSET) };
    if source == 0 {
        return 0;
    }
    // The flags are the low half of the last of the eleven words.
    let flags = unsafe { *((source + (WITNESS_TABLE_WORDS - 1) * POINTER_SIZE) as *const u32) };
    let words = if flags & VWT_HAS_ENUM_WITNESSES != 0 {
        ENUM_WITNESS_TABLE_WORDS
    } else {
        WITNESS_TABLE_WORDS
    };
    let copy = guest_allocate_zeroed(ENUM_WITNESS_TABLE_WORDS * POINTER_SIZE, MINIMUM_ALIGNMENT_MASK);
    if !copy.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(source as *const u8, copy, words * POINTER_SIZE) };
    }
    copy as usize
}

fn complete_metadata(completion: usize, metadata: usize, pattern: usize) {
    if completion == 0 {
        return;
    }
    // Returns a metadata dependency: (other type, required state), both zero when done.
    let complete: extern "C" fn(usize, *mut usize, usize) -> MetadataResponse =
        unsafe { std::mem::transmute(completion) };
    let mut context = [0usize; COMPLETION_CONTEXT_WORDS];
    let dependency = complete(metadata, context.as_mut_ptr(), pattern);
    if !dependency.value.is_null() {
        crate::log!(
            "Swift metadata {metadata:#x} waits on {:#x}, which is not tracked",
            dependency.value as usize
        );
    }
}

/// Returns the cached metadata for `key`, building it once across threads.
///
/// `build` calls `publish` as soon as the metadata exists, so that a type can refer to itself.
/// Guest code runs with no lock held.
fn build_once(key: Key, build: impl FnOnce(&dyn Fn(usize)) -> usize) -> usize {
    // Not `thread::current()`: a game may get here from a thread's end, where that stops the program.
    let current = unsafe { libc::pthread_self() };
    let lock = || CACHE.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut entries = lock();
    loop {
        match entries.get_or_insert_with(HashMap::default).get(&key) {
            Some(&Entry::Ready(value)) => return value,
            Some(&Entry::Building { owner, value }) if owner == current => return value,
            Some(_) => {
                entries = CACHE
                    .finished
                    .wait(entries)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            None => break,
        }
    }
    let started = Entry::Building {
        owner: current,
        value: 0,
    };
    entries
        .get_or_insert_with(HashMap::default)
        .insert(key.clone(), started);
    drop(entries);
    let publish = |value| {
        let entry = Entry::Building { owner: current, value };
        lock().get_or_insert_with(HashMap::default).insert(key.clone(), entry);
    };
    let value = build(&publish);
    lock()
        .get_or_insert_with(HashMap::default)
        .insert(key, Entry::Ready(value));
    CACHE.finished.notify_all();
    value
}
