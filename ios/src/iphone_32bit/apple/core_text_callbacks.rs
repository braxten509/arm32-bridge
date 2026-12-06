//! CoreText 32-bit paragraph style, run-delegate, and font-collection callback bridges.
//!
//! Used by `apple::register`. Bridges `CTParagraphStyleCreate` and
//! `CTParagraphStyleGetValueForSpecifier` struct/value layout conversions, `CTRunDelegateCreate`
//! and `CTRunDelegateGetRefCon` guest callbacks, `CTFontCollection` sort callbacks, and
//! `CTFontDescriptorMatchFontDescriptorsWithProgressHandler`.
//!
//! Uses `arm32_bridge::engine::runtime` and `super::{host_fn, object_to_guest, object_to_host}`.
//!
//! Main parts, in order: specifier constants, callback tables and host C structs, public
//! `register`, and private guest callback trampolines.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple_system::mach::BlockHeader;

use super::{host_fn, object_to_guest, object_to_host};

const SPECIFIER_ALIGNMENT: u32 = 0;
const SPECIFIER_TAB_STOPS: u32 = 4;
const SPECIFIER_LINE_BREAK_MODE: u32 = 6;
const SPECIFIER_BASE_WRITING_DIRECTION: u32 = 13;
const SPECIFIER_LINE_BOUNDS_OPTIONS: u32 = 17;
const SPECIFIER_COUNT: u32 = 18;
const GUEST_PARAGRAPH_SETTING_SIZE: u32 = 12;
const GUEST_SETTING_SIZE_OFFSET: u32 = 4;
const GUEST_SETTING_VALUE_OFFSET: u32 = 8;
const GUEST_DELEGATE_DEALLOC_OFFSET: u32 = 4;
const GUEST_DELEGATE_ASCENT_OFFSET: u32 = 8;
const GUEST_DELEGATE_DESCENT_OFFSET: u32 = 12;
const GUEST_DELEGATE_WIDTH_OFFSET: u32 = 16;
const GUEST_BLOCK_INVOKE_OFFSET: u32 = 12;
const GUEST_WORD_BYTES: usize = 4;
const HOST_VALUE_BYTES: usize = 8;

#[repr(C)]
struct HostParagraphSetting {
    specifier: u32,
    value_size: usize,
    value: *const u8,
}

#[repr(C)]
struct HostRunDelegateCallbacks {
    version: isize,
    dealloc: Option<extern "C" fn(usize)>,
    get_ascent: Option<extern "C" fn(usize) -> f64>,
    get_descent: Option<extern "C" fn(usize) -> f64>,
    get_width: Option<extern "C" fn(usize) -> f64>,
}

#[derive(Clone, Copy)]
struct GuestDelegateEntry {
    guest_context: u32,
    dealloc: u32,
    get_ascent: u32,
    get_descent: u32,
    get_width: u32,
}

#[derive(Clone, Copy)]
struct GuestSortEntry {
    callback: u32,
    guest_context: u32,
}

#[repr(C)]
struct ProgressBlockShim {
    header: BlockHeader,
    guest_block: u32,
    guest_invoke: u32,
}

static NEXT_DELEGATE_KEY: AtomicUsize = AtomicUsize::new(1);
static DELEGATE_CALLBACKS: Mutex<Option<HashMap<usize, GuestDelegateEntry>>> = Mutex::new(None);
static NEXT_SORT_KEY: AtomicUsize = AtomicUsize::new(1);
static SORT_CALLBACKS: Mutex<Option<HashMap<usize, GuestSortEntry>>> = Mutex::new(None);

/// Registers the 6 paragraph-style, run-delegate, and collection-callback 32-bit CoreText bridges.
pub fn register() {
    let function = |name: &str, handler: Option<runtime::Handler>| {
        super::super::function(name, handler.expect(name));
    };

    function(
        "CTParagraphStyleCreate",
        handler!(|uc, args| {
            let (guest_settings, count) = (args.u32(), args.u32() as usize);
            type CreateFunction = unsafe extern "C" fn(*const HostParagraphSetting, usize) -> usize;
            let Some(create) = host_fn!("CTParagraphStyleCreate": CreateFunction) else {
                return super::no_host_function(uc, "CTParagraphStyleCreate");
            };
            if guest_settings == 0 || count == 0 {
                return Ret::U32(object_to_guest(unsafe { create(std::ptr::null(), 0) }));
            }
            let mut storage: Vec<[u8; 8]> = Vec::with_capacity(count);
            let mut entries: Vec<(u32, usize)> = Vec::with_capacity(count);
            for index in 0..count {
                let entry = guest_settings + index as u32 * GUEST_PARAGRAPH_SETTING_SIZE;
                let specifier = mem().read_u32(entry);
                let value_size = mem().read_u32(entry + GUEST_SETTING_SIZE_OFFSET) as usize;
                let value_address = mem().read_u32(entry + GUEST_SETTING_VALUE_OFFSET);
                if value_address == 0 || value_size == 0 || specifier >= SPECIFIER_COUNT {
                    continue;
                }
                let mut slot = [0u8; HOST_VALUE_BYTES];
                let host_size = match specifier {
                    SPECIFIER_ALIGNMENT | SPECIFIER_LINE_BREAK_MODE | SPECIFIER_BASE_WRITING_DIRECTION => {
                        slot[0] = mem().read_u8(value_address);
                        1
                    }
                    SPECIFIER_TAB_STOPS if value_size >= GUEST_WORD_BYTES => {
                        let host_array = object_to_host(mem().read_u32(value_address));
                        slot.copy_from_slice(&(host_array as u64).to_ne_bytes());
                        HOST_VALUE_BYTES
                    }
                    SPECIFIER_LINE_BOUNDS_OPTIONS if value_size >= GUEST_WORD_BYTES => {
                        let options = mem().read_u32(value_address) as usize;
                        slot.copy_from_slice(&(options as u64).to_ne_bytes());
                        HOST_VALUE_BYTES
                    }
                    _ if value_size >= GUEST_WORD_BYTES => {
                        let float_value = f64::from(f32::from_bits(mem().read_u32(value_address)));
                        slot.copy_from_slice(&float_value.to_ne_bytes());
                        HOST_VALUE_BYTES
                    }
                    _ => continue,
                };
                storage.push(slot);
                entries.push((specifier, host_size));
            }
            let host_settings: Vec<HostParagraphSetting> = entries
                .iter()
                .enumerate()
                .map(|(index, &(specifier, host_size))| HostParagraphSetting {
                    specifier,
                    value_size: host_size,
                    value: storage[index].as_ptr(),
                })
                .collect();
            let result = unsafe { create(host_settings.as_ptr(), host_settings.len()) };
            Ret::U32(object_to_guest(result))
        }),
    );

    function(
        "CTParagraphStyleGetValueForSpecifier",
        handler!(|uc, args| {
            let (style, specifier, buffer_size, buffer) =
                (object_to_host(args.u32()), args.u32(), args.u32() as usize, args.u32());
            type GetValueFunction = unsafe extern "C" fn(usize, u32, usize, *mut u8) -> u8;
            let Some(get_value) = host_fn!("CTParagraphStyleGetValueForSpecifier": GetValueFunction) else {
                return super::no_host_function(uc, "CTParagraphStyleGetValueForSpecifier");
            };
            if buffer == 0 || buffer_size == 0 {
                return Ret::U32(0);
            }
            let mut host_slot = [0u8; HOST_VALUE_BYTES];
            let host_size = match specifier {
                SPECIFIER_ALIGNMENT | SPECIFIER_LINE_BREAK_MODE | SPECIFIER_BASE_WRITING_DIRECTION => 1,
                _ => HOST_VALUE_BYTES,
            };
            let ok = unsafe { get_value(style, specifier, host_size, host_slot.as_mut_ptr()) } != 0;
            if !ok {
                return Ret::U32(0);
            }
            let wrote = match specifier {
                SPECIFIER_ALIGNMENT | SPECIFIER_LINE_BREAK_MODE | SPECIFIER_BASE_WRITING_DIRECTION => {
                    mem().write_u8(buffer, host_slot[0]);
                    true
                }
                SPECIFIER_TAB_STOPS if buffer_size >= GUEST_WORD_BYTES => {
                    let host_object = usize::from_ne_bytes(host_slot);
                    mem().write_u32(buffer, object_to_guest(host_object));
                    true
                }
                SPECIFIER_LINE_BOUNDS_OPTIONS if buffer_size >= GUEST_WORD_BYTES => {
                    let value = usize::from_ne_bytes(host_slot) as u32;
                    mem().write_u32(buffer, value);
                    true
                }
                _ if buffer_size >= GUEST_WORD_BYTES => {
                    let value = f64::from_ne_bytes(host_slot) as f32;
                    mem().write_u32(buffer, value.to_bits());
                    true
                }
                _ => false,
            };
            Ret::U32(u32::from(wrote))
        }),
    );

    function(
        "CTRunDelegateCreate",
        handler!(|uc, args| {
            let (callbacks_address, guest_context) = (args.u32(), args.u32());
            type CreateDelegateFunction = unsafe extern "C" fn(*const HostRunDelegateCallbacks, usize) -> usize;
            let Some(create) = host_fn!("CTRunDelegateCreate": CreateDelegateFunction) else {
                return super::no_host_function(uc, "CTRunDelegateCreate");
            };
            if callbacks_address == 0 {
                return Ret::U32(0);
            }
            let version = mem().read_u32(callbacks_address) as i32 as isize;
            let dealloc = mem().read_u32(callbacks_address + GUEST_DELEGATE_DEALLOC_OFFSET);
            let get_ascent = mem().read_u32(callbacks_address + GUEST_DELEGATE_ASCENT_OFFSET);
            let get_descent = mem().read_u32(callbacks_address + GUEST_DELEGATE_DESCENT_OFFSET);
            let get_width = mem().read_u32(callbacks_address + GUEST_DELEGATE_WIDTH_OFFSET);
            let key = NEXT_DELEGATE_KEY.fetch_add(1, Ordering::Relaxed);
            DELEGATE_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    GuestDelegateEntry {
                        guest_context,
                        dealloc,
                        get_ascent,
                        get_descent,
                        get_width,
                    },
                );
            let host_callbacks = HostRunDelegateCallbacks {
                version,
                dealloc: Some(delegate_dealloc_trampoline),
                get_ascent: (get_ascent != 0).then_some(delegate_ascent_trampoline as extern "C" fn(usize) -> f64),
                get_descent: (get_descent != 0).then_some(delegate_descent_trampoline as extern "C" fn(usize) -> f64),
                get_width: (get_width != 0).then_some(delegate_width_trampoline as extern "C" fn(usize) -> f64),
            };
            let delegate = unsafe { create(&host_callbacks, key) };
            if delegate == 0 {
                DELEGATE_CALLBACKS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&key));
            }
            Ret::U32(object_to_guest(delegate))
        }),
    );

    function(
        "CTRunDelegateGetRefCon",
        handler!(|uc, args| {
            let delegate = object_to_host(args.u32());
            type GetContextFunction = unsafe extern "C" fn(usize) -> usize;
            let Some(get_context) = host_fn!("CTRunDelegateGetRefCon": GetContextFunction) else {
                return super::no_host_function(uc, "CTRunDelegateGetRefCon");
            };
            let host_key = unsafe { get_context(delegate) };
            let guest_context = DELEGATE_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_ref()
                .and_then(|table| table.get(&host_key).map(|entry| entry.guest_context))
                .unwrap_or(host_key as u32);
            Ret::U32(guest_context)
        }),
    );

    function(
        "CTFontCollectionCreateMatchingFontDescriptorsSortedWithCallback",
        handler!(|uc, args| {
            let (collection, callback, guest_context) = (object_to_host(args.u32()), args.u32(), args.u32());
            type SortFunction =
                unsafe extern "C" fn(usize, Option<extern "C" fn(usize, usize, usize) -> isize>, usize) -> usize;
            let Some(sort_descriptors) =
                host_fn!("CTFontCollectionCreateMatchingFontDescriptorsSortedWithCallback": SortFunction)
            else {
                return super::no_host_function(uc, "CTFontCollectionCreateMatchingFontDescriptorsSortedWithCallback");
            };
            if callback == 0 {
                return Ret::U32(object_to_guest(unsafe { sort_descriptors(collection, None, 0) }));
            }
            let key = NEXT_SORT_KEY.fetch_add(1, Ordering::Relaxed);
            SORT_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    GuestSortEntry {
                        callback,
                        guest_context,
                    },
                );
            let result = unsafe { sort_descriptors(collection, Some(sort_descriptors_trampoline), key) };
            SORT_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&key));
            Ret::U32(object_to_guest(result))
        }),
    );

    function(
        "CTFontDescriptorMatchFontDescriptorsWithProgressHandler",
        handler!(|uc, args| {
            let (descriptors, mandatory, progress_block) =
                (object_to_host(args.u32()), object_to_host(args.u32()), args.u32());
            type MatchFunction = unsafe extern "C" fn(usize, usize, *const u8) -> u8;
            let Some(match_descriptors) =
                host_fn!("CTFontDescriptorMatchFontDescriptorsWithProgressHandler": MatchFunction)
            else {
                return super::no_host_function(uc, "CTFontDescriptorMatchFontDescriptorsWithProgressHandler");
            };
            let guest_invoke = if progress_block != 0 {
                mem().read_u32(progress_block + GUEST_BLOCK_INVOKE_OFFSET)
            } else {
                0
            };
            let shim = ProgressBlockShim {
                header: BlockHeader {
                    isa: 0,
                    flags: 0,
                    reserved: 0,
                    invoke: descriptor_progress_trampoline as usize,
                    descriptor: std::ptr::null(),
                },
                guest_block: progress_block,
                guest_invoke,
            };
            let block_pointer = if guest_invoke != 0 {
                &shim.header as *const BlockHeader as *const u8
            } else {
                std::ptr::null()
            };
            let result = unsafe { match_descriptors(descriptors, mandatory, block_pointer) };
            Ret::U32(u32::from(result != 0))
        }),
    );
}

fn invoke_delegate_metric(key: usize, select: impl FnOnce(GuestDelegateEntry) -> u32) -> f64 {
    let entry = DELEGATE_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else {
        return 0.0;
    };
    let function = select(state);
    if function == 0 {
        return 0.0;
    }
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    super::super::call(uc, function, &[state.guest_context]).map_or(0.0, |bits| f64::from(f32::from_bits(bits as u32)))
}

extern "C" fn delegate_dealloc_trampoline(key: usize) {
    let removed = DELEGATE_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    let Some(state) = removed else {
        return;
    };
    if state.dealloc == 0 {
        return;
    }
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let _ = super::super::call(uc, state.dealloc, &[state.guest_context]);
}

extern "C" fn delegate_ascent_trampoline(key: usize) -> f64 {
    invoke_delegate_metric(key, |state| state.get_ascent)
}

extern "C" fn delegate_descent_trampoline(key: usize) -> f64 {
    invoke_delegate_metric(key, |state| state.get_descent)
}

extern "C" fn delegate_width_trampoline(key: usize) -> f64 {
    invoke_delegate_metric(key, |state| state.get_width)
}

extern "C" fn sort_descriptors_trampoline(first: usize, second: usize, key: usize) -> isize {
    let entry = SORT_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else {
        return 0;
    };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    super::super::call(
        uc,
        state.callback,
        &[object_to_guest(first), object_to_guest(second), state.guest_context],
    )
    .map_or(0, |result| result as u32 as i32 as isize)
}

extern "C" fn descriptor_progress_trampoline(block: *const BlockHeader, state: u32, progress_parameter: usize) -> u8 {
    if block.is_null() {
        return 1;
    }
    let shim = unsafe { &*(block as *const ProgressBlockShim) };
    if shim.guest_invoke == 0 {
        return 1;
    }
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    super::super::call(
        uc,
        shim.guest_invoke,
        &[shim.guest_block, state, object_to_guest(progress_parameter)],
    )
    .map_or(1, |value| u8::from((value & 0xFF) != 0))
}
