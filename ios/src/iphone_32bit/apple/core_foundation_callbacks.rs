//! 32-bit CoreFoundation standard and custom collection callback-table bridges.
//!
//! Used by `super::core_foundation_collections` and `super::core_foundation_containers`. Lazily
//! exports Apple's 9 standard callback globals filled with callable 32-bit stub addresses, detects
//! both exact-address and by-value copies of those standard tables, and maps distinct custom guest
//! callback tables onto a 32-slot deduplicated host trampoline pool.
//!
//! Uses `crate::apple::core_data::core_foundation::{FiveFieldCallBacks, SixFieldCallBacks}`,
//! `arm32_bridge::engine::runtime`, and `super::{host_data, host_fn, object_to_guest,
//! object_to_host}`.
//!
//! Main parts, in order: slot-pool constants, callback descriptor types, standard cell definitions,
//! public `register_callback_constants` and `resolve_*_callbacks` functions, macro-generated
//! 32-slot host-to-guest trampolines, and callable standard ARMv7 callback stub handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};

use crate::apple::core_data::core_foundation::{FiveFieldCallBacks, SixFieldCallBacks};

use super::{host_data, host_fn, object_to_guest, object_to_host};

const WORD_SIZE: u32 = 4;
const FIVE_FIELD_WORDS: usize = 5;
const SIX_FIELD_WORDS: usize = 6;
const CUSTOM_CALLBACK_SLOTS: usize = 32;

const STANDARD_RETAIN_STUB: &str = "__cf_callback_type_retain";
const STANDARD_COPY_STRING_STUB: &str = "__cf_callback_copy_string_retain";
const STANDARD_RELEASE_STUB: &str = "__cf_callback_type_release";
const STANDARD_DESCRIPTION_STUB: &str = "__cf_callback_type_description";
const STANDARD_EQUAL_STUB: &str = "__cf_callback_type_equal";
const STANDARD_HASH_STUB: &str = "__cf_callback_type_hash";
const STANDARD_STRING_COMPARE_STUB: &str = "__cf_callback_string_compare";

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct GuestFiveFields {
    retain: u32,
    release: u32,
    copy_description: u32,
    equal: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct GuestSixFields {
    retain: u32,
    release: u32,
    copy_description: u32,
    equal: u32,
    hash: u32,
}

#[derive(Clone, Copy)]
enum StandardKind {
    TypeFive,
    TypeSix,
    CopyStringSix,
    StringHeap,
}

/// Resolution result for a 32-bit guest CoreFoundation callback-table pointer.
pub(super) struct ResolvedCallbacks {
    /// Host pointer to pass into `CFArrayCreate`, `CFDictionaryCreate`, `CFBagCreate`, or `CFSetCreate`.
    pub host_pointer: usize,
    /// True when elements must stay raw 32-bit guest words (NULL or custom guest callbacks).
    pub raw_items: bool,
}

struct FiveSlotPool {
    by_fields: HashMap<GuestFiveFields, usize>,
    entries: [GuestFiveFields; CUSTOM_CALLBACK_SLOTS],
    host_tables: Vec<&'static FiveFieldCallBacks>,
}

struct SixSlotPool {
    by_fields: HashMap<GuestSixFields, usize>,
    entries: [GuestSixFields; CUSTOM_CALLBACK_SLOTS],
    host_tables: Vec<&'static SixFieldCallBacks>,
}

/// Registers the 9 standard CoreFoundation callback globals and their callable ARMv7 stubs.
pub(super) fn register_callback_constants() {
    super::super::function(STANDARD_RETAIN_STUB, stub_type_retain);
    super::super::function(STANDARD_COPY_STRING_STUB, stub_copy_string_retain);
    super::super::function(STANDARD_RELEASE_STUB, stub_type_release);
    super::super::function(STANDARD_DESCRIPTION_STUB, stub_type_description);
    super::super::function(STANDARD_EQUAL_STUB, stub_type_equal);
    super::super::function(STANDARD_HASH_STUB, stub_type_hash);
    super::super::function(STANDARD_STRING_COMPARE_STUB, stub_string_compare);

    register_cell("kCFTypeArrayCallBacks", FIVE_FIELD_WORDS, StandardKind::TypeFive);
    register_cell(
        "kCFTypeDictionaryValueCallBacks",
        FIVE_FIELD_WORDS,
        StandardKind::TypeFive,
    );
    register_cell("kCFTypeDictionaryKeyCallBacks", SIX_FIELD_WORDS, StandardKind::TypeSix);
    register_cell(
        "kCFCopyStringDictionaryKeyCallBacks",
        SIX_FIELD_WORDS,
        StandardKind::CopyStringSix,
    );
    register_cell("kCFTypeSetCallBacks", SIX_FIELD_WORDS, StandardKind::TypeSix);
    register_cell(
        "kCFCopyStringSetCallBacks",
        SIX_FIELD_WORDS,
        StandardKind::CopyStringSix,
    );
    register_cell("kCFTypeBagCallBacks", SIX_FIELD_WORDS, StandardKind::TypeSix);
    register_cell(
        "kCFCopyStringBagCallBacks",
        SIX_FIELD_WORDS,
        StandardKind::CopyStringSix,
    );
    register_cell(
        "kCFStringBinaryHeapCallBacks",
        FIVE_FIELD_WORDS,
        StandardKind::StringHeap,
    );
}

/// Resolves a 32-bit 5-field callback struct (`CFArrayCallBacks` / `CFDictionaryValueCallBacks`).
pub(super) fn resolve_five_callbacks(guest_address: u32, standard_names: &[&str]) -> ResolvedCallbacks {
    if guest_address == 0 {
        return ResolvedCallbacks {
            host_pointer: 0,
            raw_items: true,
        };
    }
    if let Some(host) = match_standard_address(guest_address, standard_names) {
        return ResolvedCallbacks {
            host_pointer: host,
            raw_items: false,
        };
    }
    let fields = GuestFiveFields {
        retain: mem().read_u32(guest_address + WORD_SIZE),
        release: mem().read_u32(guest_address + WORD_SIZE * 2),
        copy_description: mem().read_u32(guest_address + WORD_SIZE * 3),
        equal: mem().read_u32(guest_address + WORD_SIZE * 4),
    };
    if fields == GuestFiveFields::default() {
        return ResolvedCallbacks {
            host_pointer: 0,
            raw_items: true,
        };
    }
    if let Some(host) = match_standard_five_fields(fields, standard_names) {
        return ResolvedCallbacks {
            host_pointer: host,
            raw_items: false,
        };
    }
    ResolvedCallbacks {
        host_pointer: allocate_five_slot(fields),
        raw_items: true,
    }
}

/// Resolves a 32-bit 6-field callback struct (`CFDictionaryKeyCallBacks` / `CFSet` / `CFBag`).
pub(super) fn resolve_six_callbacks(guest_address: u32, standard_names: &[&str]) -> ResolvedCallbacks {
    if guest_address == 0 {
        return ResolvedCallbacks {
            host_pointer: 0,
            raw_items: true,
        };
    }
    if let Some(host) = match_standard_address(guest_address, standard_names) {
        return ResolvedCallbacks {
            host_pointer: host,
            raw_items: false,
        };
    }
    let fields = GuestSixFields {
        retain: mem().read_u32(guest_address + WORD_SIZE),
        release: mem().read_u32(guest_address + WORD_SIZE * 2),
        copy_description: mem().read_u32(guest_address + WORD_SIZE * 3),
        equal: mem().read_u32(guest_address + WORD_SIZE * 4),
        hash: mem().read_u32(guest_address + WORD_SIZE * 5),
    };
    if fields == GuestSixFields::default() {
        return ResolvedCallbacks {
            host_pointer: 0,
            raw_items: true,
        };
    }
    if let Some(host) = match_standard_six_fields(fields, standard_names) {
        return ResolvedCallbacks {
            host_pointer: host,
            raw_items: false,
        };
    }
    ResolvedCallbacks {
        host_pointer: allocate_six_slot(fields),
        raw_items: true,
    }
}

/// Resolves `kCFStringBinaryHeapCallBacks` by address or by-value copy (else 0 for raw heap).
pub(super) fn resolve_heap_callbacks(guest_address: u32) -> usize {
    const NAMES: &[&str] = &["kCFStringBinaryHeapCallBacks"];
    if guest_address == 0 {
        return 0;
    }
    if let Some(host) = match_standard_address(guest_address, NAMES) {
        return host;
    }
    let expected = standard_words(StandardKind::StringHeap);
    let matches =
        (1..FIVE_FIELD_WORDS).all(|index| mem().read_u32(guest_address + index as u32 * WORD_SIZE) == expected[index]);
    if matches {
        host_data("kCFStringBinaryHeapCallBacks").unwrap_or(0)
    } else {
        0
    }
}

fn callback_cells() -> &'static Mutex<HashMap<u32, &'static str>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, &'static str>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn five_pool() -> &'static Mutex<FiveSlotPool> {
    static POOL: OnceLock<Mutex<FiveSlotPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        Mutex::new(FiveSlotPool {
            by_fields: HashMap::new(),
            entries: [GuestFiveFields::default(); CUSTOM_CALLBACK_SLOTS],
            host_tables: Vec::new(),
        })
    })
}

fn six_pool() -> &'static Mutex<SixSlotPool> {
    static POOL: OnceLock<Mutex<SixSlotPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        Mutex::new(SixSlotPool {
            by_fields: HashMap::new(),
            entries: [GuestSixFields::default(); CUSTOM_CALLBACK_SLOTS],
            host_tables: Vec::new(),
        })
    })
}

fn standard_words(kind: StandardKind) -> [u32; SIX_FIELD_WORDS] {
    let retain = runtime::stub_for(STANDARD_RETAIN_STUB);
    let copy_string = runtime::stub_for(STANDARD_COPY_STRING_STUB);
    let release = runtime::stub_for(STANDARD_RELEASE_STUB);
    let description = runtime::stub_for(STANDARD_DESCRIPTION_STUB);
    let equal = runtime::stub_for(STANDARD_EQUAL_STUB);
    let hash = runtime::stub_for(STANDARD_HASH_STUB);
    let compare = runtime::stub_for(STANDARD_STRING_COMPARE_STUB);
    match kind {
        StandardKind::TypeFive => [0, retain, release, description, equal, 0],
        StandardKind::TypeSix => [0, retain, release, description, equal, hash],
        StandardKind::CopyStringSix => [0, copy_string, release, description, equal, hash],
        StandardKind::StringHeap => [0, retain, release, description, compare, 0],
    }
}

fn register_cell(name: &'static str, word_count: usize, kind: StandardKind) {
    super::super::data(name, move || {
        let cell = super::super::alloc_permanent(word_count as u32 * WORD_SIZE, WORD_SIZE);
        let words = standard_words(kind);
        for (index, &word) in words.iter().take(word_count).enumerate() {
            mem().write_u32(cell + index as u32 * WORD_SIZE, word);
        }
        callback_cells()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(cell, name);
        cell
    });
}

fn match_standard_address(guest_address: u32, names: &[&str]) -> Option<usize> {
    let cell_name = callback_cells()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&guest_address)
        .copied()?;
    names.contains(&cell_name).then(|| host_data(cell_name)).flatten()
}

fn match_standard_five_fields(fields: GuestFiveFields, names: &[&str]) -> Option<usize> {
    let words = standard_words(StandardKind::TypeFive);
    let matches = fields.retain == words[1] && fields.release == words[2] && fields.equal == words[4];
    matches
        .then(|| names.first().and_then(|name| host_data(name)))
        .flatten()
}

fn match_standard_six_fields(fields: GuestSixFields, names: &[&str]) -> Option<usize> {
    let type_words = standard_words(StandardKind::TypeSix);
    if fields.retain == type_words[1] && fields.release == type_words[2] && fields.equal == type_words[4] {
        return names
            .iter()
            .find(|name| name.starts_with("kCFType"))
            .and_then(|name| host_data(name));
    }
    let copy_words = standard_words(StandardKind::CopyStringSix);
    if fields.retain == copy_words[1] && fields.release == copy_words[2] && fields.equal == copy_words[4] {
        return names
            .iter()
            .find(|name| name.starts_with("kCFCopyString"))
            .and_then(|name| host_data(name));
    }
    None
}

fn allocate_five_slot(fields: GuestFiveFields) -> usize {
    let mut pool = five_pool().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&slot) = pool.by_fields.get(&fields) {
        return std::ptr::from_ref(pool.host_tables[slot]) as usize;
    }
    let slot = pool.host_tables.len();
    if slot >= CUSTOM_CALLBACK_SLOTS {
        crate::log!("32-bit: custom 5-field CF callback pool full; falling back to NULL callbacks");
        return 0;
    }
    pool.entries[slot] = fields;
    let table: &'static FiveFieldCallBacks = Box::leak(Box::new(FiveFieldCallBacks {
        version: 0,
        retain: (fields.retain != 0).then_some(FIVE_RETAIN[slot]),
        release: (fields.release != 0).then_some(FIVE_RELEASE[slot]),
        copy_description: (fields.copy_description != 0).then_some(FIVE_DESCRIPTION[slot]),
        equal: (fields.equal != 0).then_some(FIVE_EQUAL[slot]),
    }));
    pool.host_tables.push(table);
    pool.by_fields.insert(fields, slot);
    std::ptr::from_ref(table) as usize
}

fn allocate_six_slot(fields: GuestSixFields) -> usize {
    let mut pool = six_pool().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&slot) = pool.by_fields.get(&fields) {
        return std::ptr::from_ref(pool.host_tables[slot]) as usize;
    }
    let slot = pool.host_tables.len();
    if slot >= CUSTOM_CALLBACK_SLOTS {
        crate::log!("32-bit: custom 6-field CF callback pool full; falling back to NULL callbacks");
        return 0;
    }
    pool.entries[slot] = fields;
    let table: &'static SixFieldCallBacks = Box::leak(Box::new(SixFieldCallBacks {
        version: 0,
        retain: (fields.retain != 0).then_some(SIX_RETAIN[slot]),
        release: (fields.release != 0).then_some(SIX_RELEASE[slot]),
        copy_description: (fields.copy_description != 0).then_some(SIX_DESCRIPTION[slot]),
        equal: (fields.equal != 0).then_some(SIX_EQUAL[slot]),
        hash: (fields.hash != 0).then_some(SIX_HASH[slot]),
    }));
    pool.host_tables.push(table);
    pool.by_fields.insert(fields, slot);
    std::ptr::from_ref(table) as usize
}

fn call_guest_word(address: u32, arguments: &[u32], fallback: u32) -> u32 {
    if address == 0 {
        return fallback;
    }
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    super::super::call(engine, address, arguments).map_or(fallback, |value| value as u32)
}

fn invoke_five_retain(slot: usize, value: usize) -> usize {
    let callback = five_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .retain;
    call_guest_word(callback, &[0, value as u32], value as u32) as usize
}

fn invoke_five_release(slot: usize, value: usize) {
    let callback = five_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .release;
    let _ = call_guest_word(callback, &[0, value as u32], 0);
}

fn invoke_five_description(slot: usize, value: usize) -> usize {
    let callback = five_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .copy_description;
    object_to_host(call_guest_word(callback, &[value as u32], 0))
}

fn invoke_five_equal(slot: usize, first: usize, second: usize) -> bool {
    let callback = five_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .equal;
    call_guest_word(callback, &[first as u32, second as u32], u32::from(first == second)) & 0xFF != 0
}

fn invoke_six_retain(slot: usize, value: usize) -> usize {
    let callback = six_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .retain;
    call_guest_word(callback, &[0, value as u32], value as u32) as usize
}

fn invoke_six_release(slot: usize, value: usize) {
    let callback = six_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .release;
    let _ = call_guest_word(callback, &[0, value as u32], 0);
}

fn invoke_six_description(slot: usize, value: usize) -> usize {
    let callback = six_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .copy_description;
    object_to_host(call_guest_word(callback, &[value as u32], 0))
}

fn invoke_six_equal(slot: usize, first: usize, second: usize) -> bool {
    let callback = six_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .equal;
    call_guest_word(callback, &[first as u32, second as u32], u32::from(first == second)) & 0xFF != 0
}

fn invoke_six_hash(slot: usize, value: usize) -> usize {
    let callback = six_pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries[slot]
        .hash;
    call_guest_word(callback, &[value as u32], value as u32) as usize
}

macro_rules! define_slot_tables {
    ($($slot:literal),* $(,)?) => {
        const FIVE_RETAIN: [extern "C" fn(usize, usize) -> usize; CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(_allocator: usize, value: usize) -> usize {
                invoke_five_retain($slot, value)
            }
            trampoline
        }),*];
        const FIVE_RELEASE: [extern "C" fn(usize, usize); CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(_allocator: usize, value: usize) {
                invoke_five_release($slot, value);
            }
            trampoline
        }),*];
        const FIVE_DESCRIPTION: [extern "C" fn(usize) -> usize; CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(value: usize) -> usize {
                invoke_five_description($slot, value)
            }
            trampoline
        }),*];
        const FIVE_EQUAL: [extern "C" fn(usize, usize) -> bool; CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(first: usize, second: usize) -> bool {
                invoke_five_equal($slot, first, second)
            }
            trampoline
        }),*];
        const SIX_RETAIN: [extern "C" fn(usize, usize) -> usize; CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(_allocator: usize, value: usize) -> usize {
                invoke_six_retain($slot, value)
            }
            trampoline
        }),*];
        const SIX_RELEASE: [extern "C" fn(usize, usize); CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(_allocator: usize, value: usize) {
                invoke_six_release($slot, value);
            }
            trampoline
        }),*];
        const SIX_DESCRIPTION: [extern "C" fn(usize) -> usize; CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(value: usize) -> usize {
                invoke_six_description($slot, value)
            }
            trampoline
        }),*];
        const SIX_EQUAL: [extern "C" fn(usize, usize) -> bool; CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(first: usize, second: usize) -> bool {
                invoke_six_equal($slot, first, second)
            }
            trampoline
        }),*];
        const SIX_HASH: [extern "C" fn(usize) -> usize; CUSTOM_CALLBACK_SLOTS] = [$({
            extern "C" fn trampoline(value: usize) -> usize {
                invoke_six_hash($slot, value)
            }
            trampoline
        }),*];
    };
}

define_slot_tables!(
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30,
    31
);

fn stub_type_retain(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, guest) = (args.u32(), args.u32());
    let host = object_to_host(guest);
    if host != 0 {
        if let Some(retain) = host_fn!("CFRetain": unsafe extern "C" fn(usize) -> usize) {
            unsafe { retain(host) };
        }
    }
    Ret::U32(guest)
}

fn stub_copy_string_retain(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, guest) = (args.u32(), args.u32());
    let host = object_to_host(guest);
    if host != 0 {
        if let Some(copy) = host_fn!("CFStringCreateCopy": unsafe extern "C" fn(usize, usize) -> usize) {
            return Ret::U32(object_to_guest(unsafe { copy(0, host) }));
        }
    }
    Ret::U32(guest)
}

fn stub_type_release(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, guest) = (args.u32(), args.u32());
    let host = object_to_host(guest);
    if host != 0 {
        if let Some(release) = host_fn!("CFRelease": unsafe extern "C" fn(usize)) {
            unsafe { release(host) };
        }
    }
    Ret::Void
}

fn stub_type_description(_uc: &mut Uc, args: &mut Args) -> Ret {
    let host = object_to_host(args.u32());
    let Some(describe) = host_fn!("CFCopyDescription": unsafe extern "C" fn(usize) -> usize) else {
        return Ret::U32(0);
    };
    Ret::U32(object_to_guest(unsafe { describe(host) }))
}

fn stub_type_equal(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (first, second) = (object_to_host(args.u32()), object_to_host(args.u32()));
    let Some(equal) = host_fn!("CFEqual": unsafe extern "C" fn(usize, usize) -> bool) else {
        return Ret::U32(u32::from(first == second));
    };
    Ret::U32(u32::from(unsafe { equal(first, second) }))
}

fn stub_type_hash(_uc: &mut Uc, args: &mut Args) -> Ret {
    let host = object_to_host(args.u32());
    let Some(hash) = host_fn!("CFHash": unsafe extern "C" fn(usize) -> usize) else {
        return Ret::U32(0);
    };
    Ret::U32(unsafe { hash(host) } as u32)
}

fn stub_string_compare(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (first, second, _info) = (object_to_host(args.u32()), object_to_host(args.u32()), args.u32());
    let Some(compare) = host_fn!("CFStringCompare": unsafe extern "C" fn(usize, usize, usize) -> isize) else {
        return Ret::U32(0);
    };
    Ret::U32(unsafe { compare(first, second, 0) } as u32)
}
