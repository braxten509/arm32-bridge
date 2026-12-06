//! Core Graphics 32-bit `CGPDF` bridges for C-string out-pointers, polymorphic values, and callbacks.
//!
//! Used by `apple::register`. Bridges `CGPDFContextCreate`/`CreateWithURL` (`const CGRect *`),
//! `CGPDFArrayGetName`/`DictionaryGetName`/`ScannerPopName` (`const char **`),
//! `CGPDFObjectGetValue` (type-tagged out-value), `CGPDFStringGetBytePtr`,
//! `CGPDFDictionaryApplyFunction`, `CGPDFOperatorTableSetCallback`, and `CGPDFScannerCreate`.
//!
//! Uses `crate::apple::graphics::geometry::Rect`, `arm32_bridge::engine::runtime`, and
//! `super::{host_fn, object_to_guest, object_to_host}`.
//!
//! Main parts, in order: PDF type constants and guest-copy caches, public `register` for all 10
//! custom 32-bit `CGPDF*` bridges, and private guest string/callback trampolines.

use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple::graphics::geometry::Rect;

use super::{host_fn, object_to_guest, object_to_host};

const GUEST_WORD_STRIDE: u32 = 4;
const PDF_TYPE_NULL: i32 = 1;
const PDF_TYPE_BOOLEAN: i32 = 2;
const PDF_TYPE_INTEGER: i32 = 3;
const PDF_TYPE_REAL: i32 = 4;
const PDF_TYPE_NAME: i32 = 5;
const PDF_TYPE_STRING: i32 = 6;
const PDF_TYPE_ARRAY: i32 = 7;
const PDF_TYPE_DICTIONARY: i32 = 8;
const PDF_TYPE_STREAM: i32 = 9;

#[derive(Clone, Copy)]
struct DictionaryApplyEntry {
    callback: u32,
    guest_info: u32,
}

static GUEST_STRINGS: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
static GUEST_PDF_STRING_BYTES: Mutex<Option<HashMap<usize, (u32, Vec<u8>)>>> = Mutex::new(None);
static NEXT_PDF_KEY: AtomicUsize = AtomicUsize::new(1);
static DICT_APPLIERS: Mutex<Option<HashMap<usize, DictionaryApplyEntry>>> = Mutex::new(None);
static OPERATOR_CALLBACKS: Mutex<Option<HashMap<(usize, String), u32>>> = Mutex::new(None);
static SCANNER_TABLES: Mutex<Option<HashMap<usize, (usize, u32)>>> = Mutex::new(None);
static ACTIVE_OPERATOR_NAMES: Mutex<Option<HashMap<usize, String>>> = Mutex::new(None);

/// Registers the 10 custom 32-bit `CGPDF*` bridges.
pub fn register() {
    let function = |name: &str, handler: Option<runtime::Handler>| {
        super::super::function(name, handler.expect(name));
    };

    function(
        "CGPDFContextCreate",
        handler!(|uc, args| forward_pdf_context_create(uc, args, "CGPDFContextCreate")),
    );
    function(
        "CGPDFContextCreateWithURL",
        handler!(|uc, args| forward_pdf_context_create(uc, args, "CGPDFContextCreateWithURL")),
    );

    function(
        "CGPDFArrayGetName",
        handler!(|uc, args| {
            let (array, index, out_name) = (object_to_host(args.u32()), args.u32() as usize, args.u32());
            type GetNameFn = unsafe extern "C" fn(usize, usize, *mut *const c_char) -> u8;
            let Some(get_name) = host_fn!("CGPDFArrayGetName": GetNameFn) else {
                return super::no_host_function(uc, "CGPDFArrayGetName");
            };
            let mut name_pointer = std::ptr::null();
            let ok = unsafe { get_name(array, index, &mut name_pointer) } != 0;
            if ok && out_name != 0 {
                mem().write_u32(out_name, intern_host_cstr(name_pointer));
            }
            Ret::U32(u32::from(ok))
        }),
    );

    function(
        "CGPDFDictionaryGetName",
        handler!(|uc, args| {
            let (dictionary, key, out_name) = (object_to_host(args.u32()), args.u32(), args.u32());
            type GetNameFn = unsafe extern "C" fn(usize, *const c_char, *mut *const c_char) -> u8;
            let Some(get_name) = host_fn!("CGPDFDictionaryGetName": GetNameFn) else {
                return super::no_host_function(uc, "CGPDFDictionaryGetName");
            };
            let mut name_pointer = std::ptr::null();
            let ok = unsafe { get_name(dictionary, mem().host_or_null(key) as *const c_char, &mut name_pointer) } != 0;
            if ok && out_name != 0 {
                mem().write_u32(out_name, intern_host_cstr(name_pointer));
            }
            Ret::U32(u32::from(ok))
        }),
    );

    function(
        "CGPDFScannerPopName",
        handler!(|uc, args| {
            let (scanner, out_name) = (object_to_host(args.u32()), args.u32());
            type PopNameFn = unsafe extern "C" fn(usize, *mut *const c_char) -> u8;
            let Some(pop_name) = host_fn!("CGPDFScannerPopName": PopNameFn) else {
                return super::no_host_function(uc, "CGPDFScannerPopName");
            };
            let mut name_pointer = std::ptr::null();
            let ok = unsafe { pop_name(scanner, &mut name_pointer) } != 0;
            if ok && out_name != 0 {
                mem().write_u32(out_name, intern_host_cstr(name_pointer));
            }
            Ret::U32(u32::from(ok))
        }),
    );

    function(
        "CGPDFObjectGetValue",
        handler!(|uc, args| {
            let (object, kind, out_value) = (object_to_host(args.u32()), args.i32(), args.u32());
            type GetValueFn = unsafe extern "C" fn(usize, i32, *mut u8) -> u8;
            let Some(get_value) = host_fn!("CGPDFObjectGetValue": GetValueFn) else {
                return super::no_host_function(uc, "CGPDFObjectGetValue");
            };
            let mut host_slot = [0u8; 8];
            let ok = unsafe { get_value(object, kind, host_slot.as_mut_ptr()) } != 0;
            if ok && out_value != 0 {
                match kind {
                    PDF_TYPE_NULL => {}
                    PDF_TYPE_BOOLEAN => mem().write_u8(out_value, host_slot[0]),
                    PDF_TYPE_INTEGER => {
                        let value = isize::from_ne_bytes(host_slot) as i32 as u32;
                        mem().write_u32(out_value, value);
                    }
                    PDF_TYPE_REAL => {
                        let value = f64::from_ne_bytes(host_slot) as f32;
                        mem().write_u32(out_value, value.to_bits());
                    }
                    PDF_TYPE_NAME => {
                        let pointer = usize::from_ne_bytes(host_slot) as *const c_char;
                        mem().write_u32(out_value, intern_host_cstr(pointer));
                    }
                    PDF_TYPE_STRING | PDF_TYPE_ARRAY | PDF_TYPE_DICTIONARY | PDF_TYPE_STREAM => {
                        let host_handle = usize::from_ne_bytes(host_slot);
                        mem().write_u32(out_value, object_to_guest(host_handle));
                    }
                    _ => {}
                }
            }
            Ret::U32(u32::from(ok))
        }),
    );

    function(
        "CGPDFStringGetBytePtr",
        handler!(|uc, args| {
            let pdf_string = object_to_host(args.u32());
            type GetPtrFn = unsafe extern "C" fn(usize) -> *const u8;
            type GetLenFn = unsafe extern "C" fn(usize) -> usize;
            let (Some(get_pointer), Some(get_length)) = (
                host_fn!("CGPDFStringGetBytePtr": GetPtrFn),
                host_fn!("CGPDFStringGetLength": GetLenFn),
            ) else {
                return super::no_host_function(uc, "CGPDFStringGetBytePtr");
            };
            if pdf_string == 0 {
                return Ret::U32(0);
            }
            let pointer = unsafe { get_pointer(pdf_string) };
            let length = unsafe { get_length(pdf_string) };
            if pointer.is_null() {
                return Ret::U32(0);
            }
            let slice = if length > 0 {
                unsafe { std::slice::from_raw_parts(pointer, length) }
            } else {
                &[]
            };
            let mut cache = GUEST_PDF_STRING_BYTES
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let map = cache.get_or_insert_with(HashMap::new);
            if let Some((existing, stored)) = map.get(&pdf_string) {
                if stored.as_slice() == slice {
                    return Ret::U32(*existing);
                }
            }
            let guest = super::super::alloc_permanent((length + 1) as u32, 1);
            if !slice.is_empty() {
                mem().write_bytes(guest, slice);
            }
            mem().write_u8(guest + length as u32, 0);
            map.insert(pdf_string, (guest, slice.to_vec()));
            Ret::U32(guest)
        }),
    );

    function(
        "CGPDFDictionaryApplyFunction",
        handler!(|uc, args| {
            let (dictionary, callback, guest_info) = (object_to_host(args.u32()), args.u32(), args.u32());
            type ApplyFn = unsafe extern "C" fn(usize, Option<extern "C" fn(*const c_char, usize, usize)>, usize);
            let Some(apply_function) = host_fn!("CGPDFDictionaryApplyFunction": ApplyFn) else {
                return super::no_host_function(uc, "CGPDFDictionaryApplyFunction");
            };
            if callback == 0 {
                return Ret::Void;
            }
            let key = NEXT_PDF_KEY.fetch_add(1, Ordering::Relaxed);
            DICT_APPLIERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(key, DictionaryApplyEntry { callback, guest_info });
            unsafe { apply_function(dictionary, Some(dict_apply_trampoline), key) };
            DICT_APPLIERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&key));
            Ret::Void
        }),
    );

    function(
        "CGPDFOperatorTableSetCallback",
        handler!(|uc, args| {
            let (table, name_addr, guest_callback) = (object_to_host(args.u32()), args.u32(), args.u32());
            type SetFn = unsafe extern "C" fn(usize, *const c_char, Option<extern "C" fn(usize, usize)>);
            let Some(set_function) = host_fn!("CGPDFOperatorTableSetCallback": SetFn) else {
                return super::no_host_function(uc, "CGPDFOperatorTableSetCallback");
            };
            if table == 0 || name_addr == 0 {
                return Ret::Void;
            }
            let name = mem().string(name_addr);
            let mut callbacks = OPERATOR_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let map = callbacks.get_or_insert_with(HashMap::new);
            let Ok(cstring) = CString::new(name.as_str()) else {
                return Ret::Void;
            };
            if guest_callback == 0 {
                map.remove(&(table, name.clone()));
                let still_used = map.keys().any(|(_, stored_name)| stored_name == &name);
                drop(callbacks);
                if !still_used {
                    release_operator_trampoline(&name);
                }
                unsafe { set_function(table, cstring.as_ptr(), None) };
            } else {
                map.insert((table, name.clone()), guest_callback);
                drop(callbacks);
                let trampoline = register_operator_trampoline(name);
                unsafe { set_function(table, cstring.as_ptr(), trampoline) };
            }
            Ret::Void
        }),
    );

    function(
        "CGPDFScannerCreate",
        handler!(|uc, args| {
            let (content_stream, table, guest_info) =
                (object_to_host(args.u32()), object_to_host(args.u32()), args.u32());
            type CreateFn = unsafe extern "C" fn(usize, usize, usize) -> usize;
            let Some(create) = host_fn!("CGPDFScannerCreate": CreateFn) else {
                return super::no_host_function(uc, "CGPDFScannerCreate");
            };
            let key = NEXT_PDF_KEY.fetch_add(1, Ordering::Relaxed);
            SCANNER_TABLES
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(key, (table, guest_info));
            let scanner = unsafe { create(content_stream, table, key) };
            if scanner == 0 {
                SCANNER_TABLES
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|map| map.remove(&key));
            }
            Ret::U32(object_to_guest(scanner))
        }),
    );
}

fn forward_pdf_context_create(uc: &mut runtime::Uc, args: &mut runtime::Args, name: &str) -> Ret {
    let (target_object, media_box_addr, auxiliary_info) =
        (object_to_host(args.u32()), args.u32(), object_to_host(args.u32()));
    type CreateFn = unsafe extern "C" fn(usize, *const Rect, usize) -> usize;
    let Some(address) = super::host_symbol(name) else {
        return super::no_host_function(uc, name);
    };
    let rect = (media_box_addr != 0).then(|| read_guest_rect(media_box_addr));
    let pointer = rect.as_ref().map_or(std::ptr::null(), |value| value as *const Rect);
    let target: CreateFn = unsafe { std::mem::transmute(address) };
    Ret::U32(object_to_guest(unsafe {
        target(target_object, pointer, auxiliary_info)
    }))
}

fn read_guest_rect(address: u32) -> Rect {
    let read = |index: u32| f64::from(f32::from_bits(mem().read_u32(address + index * GUEST_WORD_STRIDE)));
    Rect::new(read(0), read(1), read(2), read(3))
}

fn intern_host_cstr(pointer: *const c_char) -> u32 {
    if pointer.is_null() {
        return 0;
    }
    let text = unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned();
    let mut cache = GUEST_STRINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some(&existing) = map.get(&text) {
        return existing;
    }
    let bytes = text.as_bytes();
    let guest = super::super::alloc_permanent((bytes.len() + 1) as u32, 1);
    mem().write_bytes(guest, bytes);
    mem().write_u8(guest + bytes.len() as u32, 0);
    map.insert(text, guest);
    guest
}

extern "C" fn dict_apply_trampoline(key: *const c_char, value: usize, token: usize) {
    let entry = DICT_APPLIERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&token).copied());
    let Some(state) = entry else { return };
    let guest_key = intern_host_cstr(key);
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let _ = super::super::call(
        uc,
        state.callback,
        &[guest_key, object_to_guest(value), state.guest_info],
    );
}

macro_rules! operator_trampoline_slots {
    ($($slot:literal => $fn_name:ident),* $(,)?) => {
        $(
            extern "C" fn $fn_name(scanner: usize, scanner_key: usize) {
                dispatch_operator_slot($slot, scanner, scanner_key);
            }
        )*

        const OPERATOR_TRAMPOLINES: &[extern "C" fn(usize, usize)] = &[$($fn_name),*];
    };
}

operator_trampoline_slots!(
    0 => op_slot_0, 1 => op_slot_1, 2 => op_slot_2, 3 => op_slot_3,
    4 => op_slot_4, 5 => op_slot_5, 6 => op_slot_6, 7 => op_slot_7,
    8 => op_slot_8, 9 => op_slot_9, 10 => op_slot_10, 11 => op_slot_11,
    12 => op_slot_12, 13 => op_slot_13, 14 => op_slot_14, 15 => op_slot_15,
    16 => op_slot_16, 17 => op_slot_17, 18 => op_slot_18, 19 => op_slot_19,
    20 => op_slot_20, 21 => op_slot_21, 22 => op_slot_22, 23 => op_slot_23,
    24 => op_slot_24, 25 => op_slot_25, 26 => op_slot_26, 27 => op_slot_27,
    28 => op_slot_28, 29 => op_slot_29, 30 => op_slot_30, 31 => op_slot_31,
    32 => op_slot_32, 33 => op_slot_33, 34 => op_slot_34, 35 => op_slot_35,
    36 => op_slot_36, 37 => op_slot_37, 38 => op_slot_38, 39 => op_slot_39,
    40 => op_slot_40, 41 => op_slot_41, 42 => op_slot_42, 43 => op_slot_43,
    44 => op_slot_44, 45 => op_slot_45, 46 => op_slot_46, 47 => op_slot_47,
    48 => op_slot_48, 49 => op_slot_49, 50 => op_slot_50, 51 => op_slot_51,
    52 => op_slot_52, 53 => op_slot_53, 54 => op_slot_54, 55 => op_slot_55,
    56 => op_slot_56, 57 => op_slot_57, 58 => op_slot_58, 59 => op_slot_59,
    60 => op_slot_60, 61 => op_slot_61, 62 => op_slot_62, 63 => op_slot_63,
    64 => op_slot_64, 65 => op_slot_65, 66 => op_slot_66, 67 => op_slot_67,
    68 => op_slot_68, 69 => op_slot_69, 70 => op_slot_70, 71 => op_slot_71,
    72 => op_slot_72, 73 => op_slot_73, 74 => op_slot_74, 75 => op_slot_75,
    76 => op_slot_76, 77 => op_slot_77, 78 => op_slot_78, 79 => op_slot_79,
    80 => op_slot_80, 81 => op_slot_81, 82 => op_slot_82, 83 => op_slot_83,
    84 => op_slot_84, 85 => op_slot_85, 86 => op_slot_86, 87 => op_slot_87,
    88 => op_slot_88, 89 => op_slot_89, 90 => op_slot_90, 91 => op_slot_91,
    92 => op_slot_92, 93 => op_slot_93, 94 => op_slot_94, 95 => op_slot_95,
    96 => op_slot_96, 97 => op_slot_97, 98 => op_slot_98, 99 => op_slot_99,
    100 => op_slot_100, 101 => op_slot_101, 102 => op_slot_102, 103 => op_slot_103,
    104 => op_slot_104, 105 => op_slot_105, 106 => op_slot_106, 107 => op_slot_107,
    108 => op_slot_108, 109 => op_slot_109, 110 => op_slot_110, 111 => op_slot_111,
    112 => op_slot_112, 113 => op_slot_113, 114 => op_slot_114, 115 => op_slot_115,
    116 => op_slot_116, 117 => op_slot_117, 118 => op_slot_118, 119 => op_slot_119,
    120 => op_slot_120, 121 => op_slot_121, 122 => op_slot_122, 123 => op_slot_123,
    124 => op_slot_124, 125 => op_slot_125, 126 => op_slot_126, 127 => op_slot_127,
);

fn register_operator_trampoline(name: String) -> Option<extern "C" fn(usize, usize)> {
    let mut names = ACTIVE_OPERATOR_NAMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = names.get_or_insert_with(HashMap::new);
    if let Some((&slot, _)) = map.iter().find(|(_, stored)| **stored == name) {
        return OPERATOR_TRAMPOLINES.get(slot).copied();
    }
    let slot = (0..OPERATOR_TRAMPOLINES.len()).find(|candidate| !map.contains_key(candidate))?;
    map.insert(slot, name);
    Some(OPERATOR_TRAMPOLINES[slot])
}

fn release_operator_trampoline(name: &str) {
    if let Some(map) = ACTIVE_OPERATOR_NAMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.retain(|_, stored| stored != name);
    }
}

fn dispatch_operator_slot(slot: usize, scanner: usize, scanner_key: usize) {
    let operator_name = ACTIVE_OPERATOR_NAMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&slot).cloned());
    let table_info = SCANNER_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&scanner_key).copied());
    let (Some(name), Some((table, guest_info))) = (operator_name, table_info) else {
        return;
    };
    let callback = OPERATOR_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&(table, name)).copied());
    let Some(guest_callback) = callback else { return };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let _ = super::super::call(uc, guest_callback, &[object_to_guest(scanner), guest_info]);
}
