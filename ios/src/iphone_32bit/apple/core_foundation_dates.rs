//! 32-bit CoreFoundation bridges for calendars, Gregorian dates, bundles, errors, strings, and URLs.
//!
//! Used by `super::register` to handle `armv7-apple-ios6.1` ABI mismatches: `CFCalendar*`
//! variadics, 4-byte-aligned `CFGregorianDate` (16 bytes) and `CFGregorianUnits` (28 bytes,
//! versus 32 on 64-bit), and guest symbol lookups in `CFBundleGet*Pointer*ForName*`.
//!
//! Also bridges `CFErrorCreateWithUserInfoKeysAndValues`, `CFFileSecurity*AccessControlList`,
//! `CFStringGetCharactersPtr` (with growing UTF-16 buffer cache),
//! `CFStringGetListOfAvailableEncodings`, and `CFURL*FSRef`.
//!
//! Uses `crate::apple::core_data::{collections, core_foundation, string}`,
//! `arm32_bridge::{engine::runtime, iphone_32bit}`, and `super::{host_fn, object_to_guest,
//! object_to_host}`.
//!
//! Main parts, in order: layout constants, `Utf16GuestBuffer` cache, `register`, Gregorian ABI
//! conversion helpers, calendar/date handlers, and bundle/error/string/URL handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};
use arm32_bridge::iphone_32bit;

use crate::apple::core_data::core_foundation::{
    calendar_add_values, calendar_compose_values, calendar_decompose_values, calendar_difference_values,
    CFGregorianDate, CFGregorianUnits,
};
use crate::apple::core_data::{collections, string};

use super::core_foundation_collections::WORD_SIZE;
use super::{host_fn, object_to_guest, object_to_host};

const INVALID_ENCODING: u32 = 0xFFFF_FFFF;
const GREGORIAN_UNITS_SECONDS_OFFSET: u32 = 20;
const GREGORIAN_DATE_SECOND_OFFSET: u32 = 8;
const MAXIMUM_ENCODINGS_LIST: usize = 64;
const UTF16_UNIT_BYTES: u32 = 2;

#[derive(Clone, Copy)]
struct Utf16GuestBuffer {
    guest_address: u32,
    capacity_units: usize,
}

static ENCODINGS_GUEST_ADDRESS: OnceLock<u32> = OnceLock::new();

/// Registers calendar, Gregorian, bundle lookup, error, file security, string, and URL bridges.
pub fn register() {
    super::super::function("CFCalendarAddComponents", calendar_add_components);
    super::super::function("CFCalendarComposeAbsoluteTime", calendar_compose_absolute_time);
    super::super::function("CFCalendarDecomposeAbsoluteTime", calendar_decompose_absolute_time);
    super::super::function("CFCalendarGetComponentDifference", calendar_get_component_difference);
    super::super::function("CFAbsoluteTimeGetGregorianDate", absolute_time_get_gregorian_date);
    super::super::function("CFGregorianDateGetAbsoluteTime", gregorian_date_get_absolute_time);
    super::super::function("CFGregorianDateIsValid", gregorian_date_is_valid);
    super::super::function("CFAbsoluteTimeAddGregorianUnits", absolute_time_add_gregorian_units);
    super::super::function(
        "CFAbsoluteTimeGetDifferenceAsGregorianUnits",
        absolute_time_get_difference_as_gregorian_units,
    );
    super::super::function("CFBundleGetDataPointerForName", bundle_get_data_pointer_for_name);
    super::super::function("CFBundleGetDataPointersForNames", bundle_get_data_pointers_for_names);
    super::super::function(
        "CFBundleGetFunctionPointerForName",
        bundle_get_function_pointer_for_name,
    );
    super::super::function(
        "CFBundleGetFunctionPointersForNames",
        bundle_get_function_pointers_for_names,
    );
    super::super::function(
        "CFErrorCreateWithUserInfoKeysAndValues",
        error_create_with_user_info_keys_and_values,
    );
    super::super::function(
        "CFFileSecurityCopyAccessControlList",
        file_security_copy_access_control_list,
    );
    super::super::function(
        "CFFileSecuritySetAccessControlList",
        file_security_set_access_control_list,
    );
    super::super::function("CFStringGetCharactersPtr", string_get_characters_pointer);
    super::super::function(
        "CFStringGetListOfAvailableEncodings",
        string_get_list_of_available_encodings,
    );
    super::super::function("CFURLCreateFromFSRef", url_create_from_fs_ref);
    super::super::function("CFURLGetFSRef", url_get_fs_ref);
}

fn utf16_guest_cache() -> &'static Mutex<HashMap<usize, Utf16GuestBuffer>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, Utf16GuestBuffer>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn read_gregorian_date(args: &mut Args) -> CFGregorianDate {
    let year = args.i32();
    let packed = args.u32().to_le_bytes();
    let second = args.f64();
    CFGregorianDate {
        year,
        month: packed[0] as i8,
        day: packed[1] as i8,
        hour: packed[2] as i8,
        minute: packed[3] as i8,
        second,
    }
}

fn write_gregorian_date(out_address: u32, date: CFGregorianDate) {
    if out_address == 0 {
        return;
    }
    mem().write_u32(out_address, date.year as u32);
    let packed = u32::from_le_bytes([date.month as u8, date.day as u8, date.hour as u8, date.minute as u8]);
    mem().write_u32(out_address + WORD_SIZE, packed);
    mem().write_u64(out_address + GREGORIAN_DATE_SECOND_OFFSET, date.second.to_bits());
}

fn read_gregorian_units(args: &mut Args) -> CFGregorianUnits {
    CFGregorianUnits {
        years: args.i32(),
        months: args.i32(),
        days: args.i32(),
        hours: args.i32(),
        minutes: args.i32(),
        seconds: args.f64(),
    }
}

fn write_gregorian_units(out_address: u32, units: CFGregorianUnits) {
    if out_address == 0 {
        return;
    }
    mem().write_u32(out_address, units.years as u32);
    mem().write_u32(out_address + WORD_SIZE, units.months as u32);
    mem().write_u32(out_address + WORD_SIZE * 2, units.days as u32);
    mem().write_u32(out_address + WORD_SIZE * 3, units.hours as u32);
    mem().write_u32(out_address + WORD_SIZE * 4, units.minutes as u32);
    mem().write_u64(out_address + GREGORIAN_UNITS_SECONDS_OFFSET, units.seconds.to_bits());
}

fn lookup_guest_data_symbol(name: &str) -> u32 {
    iphone_32bit::data_address(name).unwrap_or(0)
}

fn lookup_guest_function_symbol(name: &str) -> u32 {
    if iphone_32bit::provides_function(name) {
        runtime::stub_for(name)
    } else {
        0
    }
}

fn calendar_add_components(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (calendar, time_address, options, description_address) =
        (object_to_host(args.u32()), args.u32(), args.u32() as usize, args.u32());
    if time_address == 0 || description_address == 0 {
        return Ret::U32(0);
    }
    let description = mem().string(description_address);
    let values: Vec<i32> = (0..description.len()).map(|_| args.i32()).collect();
    let current = f64::from_bits(mem().read_u64(time_address));
    match calendar_add_values(calendar, current, options, &description, &values) {
        Some(updated) => {
            mem().write_u64(time_address, updated.to_bits());
            Ret::U32(1)
        }
        None => Ret::U32(0),
    }
}

fn calendar_compose_absolute_time(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (calendar, time_address, description_address) = (object_to_host(args.u32()), args.u32(), args.u32());
    if time_address == 0 || description_address == 0 {
        return Ret::U32(0);
    }
    let description = mem().string(description_address);
    let values: Vec<i32> = (0..description.len()).map(|_| args.i32()).collect();
    match calendar_compose_values(calendar, &description, &values) {
        Some(composed) => {
            mem().write_u64(time_address, composed.to_bits());
            Ret::U32(1)
        }
        None => Ret::U32(0),
    }
}

fn calendar_decompose_absolute_time(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (calendar, timestamp, description_address) = (object_to_host(args.u32()), args.f64(), args.u32());
    if description_address == 0 {
        return Ret::U32(0);
    }
    let description = mem().string(description_address);
    let out_addresses: Vec<u32> = (0..description.len()).map(|_| args.u32()).collect();
    let Some(values) = calendar_decompose_values(calendar, timestamp, &description) else {
        return Ret::U32(0);
    };
    for (address, value) in out_addresses.into_iter().zip(values) {
        if address != 0 {
            mem().write_u32(address, value as u32);
        }
    }
    Ret::U32(1)
}

fn calendar_get_component_difference(_uc: &mut Uc, args: &mut Args) -> Ret {
    let calendar = object_to_host(args.u32());
    let start = args.f64();
    let end = args.f64();
    let options = args.u32() as usize;
    let description_address = args.u32();
    if description_address == 0 {
        return Ret::U32(0);
    }
    let description = mem().string(description_address);
    let out_addresses: Vec<u32> = (0..description.len()).map(|_| args.u32()).collect();
    let Some(values) = calendar_difference_values(calendar, start, end, options, &description) else {
        return Ret::U32(0);
    };
    for (address, value) in out_addresses.into_iter().zip(values) {
        if address != 0 {
            mem().write_u32(address, value as u32);
        }
    }
    Ret::U32(1)
}

fn absolute_time_get_gregorian_date(uc: &mut Uc, args: &mut Args) -> Ret {
    let (out_address, timestamp, zone) = (args.u32(), args.f64(), object_to_host(args.u32()));
    type GetDate = unsafe extern "C" fn(f64, usize) -> CFGregorianDate;
    let Some(target) = host_fn!("CFAbsoluteTimeGetGregorianDate": GetDate) else {
        return super::no_host_function(uc, "CFAbsoluteTimeGetGregorianDate");
    };
    write_gregorian_date(out_address, unsafe { target(timestamp, zone) });
    Ret::U32(out_address)
}

fn gregorian_date_get_absolute_time(uc: &mut Uc, args: &mut Args) -> Ret {
    let (date, zone) = (read_gregorian_date(args), object_to_host(args.u32()));
    type GetTime = unsafe extern "C" fn(CFGregorianDate, usize) -> f64;
    let Some(target) = host_fn!("CFGregorianDateGetAbsoluteTime": GetTime) else {
        return super::no_host_function(uc, "CFGregorianDateGetAbsoluteTime");
    };
    Ret::F64(unsafe { target(date, zone) })
}

fn gregorian_date_is_valid(uc: &mut Uc, args: &mut Args) -> Ret {
    let (date, flags) = (read_gregorian_date(args), args.u32() as usize);
    type IsValid = unsafe extern "C" fn(CFGregorianDate, usize) -> bool;
    let Some(target) = host_fn!("CFGregorianDateIsValid": IsValid) else {
        return super::no_host_function(uc, "CFGregorianDateIsValid");
    };
    Ret::U32(u32::from(unsafe { target(date, flags) }))
}

fn absolute_time_add_gregorian_units(uc: &mut Uc, args: &mut Args) -> Ret {
    let (timestamp, zone, units) = (args.f64(), object_to_host(args.u32()), read_gregorian_units(args));
    type AddUnits = unsafe extern "C" fn(f64, usize, CFGregorianUnits) -> f64;
    let Some(target) = host_fn!("CFAbsoluteTimeAddGregorianUnits": AddUnits) else {
        return super::no_host_function(uc, "CFAbsoluteTimeAddGregorianUnits");
    };
    Ret::F64(unsafe { target(timestamp, zone, units) })
}

fn absolute_time_get_difference_as_gregorian_units(uc: &mut Uc, args: &mut Args) -> Ret {
    let out_address = args.u32();
    let first = args.f64();
    let second = args.f64();
    let zone = object_to_host(args.u32());
    let flags = args.u32() as usize;
    type Difference = unsafe extern "C" fn(f64, f64, usize, usize) -> CFGregorianUnits;
    let Some(target) = host_fn!("CFAbsoluteTimeGetDifferenceAsGregorianUnits": Difference) else {
        return super::no_host_function(uc, "CFAbsoluteTimeGetDifferenceAsGregorianUnits");
    };
    write_gregorian_units(out_address, unsafe { target(first, second, zone, flags) });
    Ret::U32(out_address)
}

fn bundle_get_data_pointer_for_name(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (_bundle, name) = (args.u32(), object_to_host(args.u32()));
    if name == 0 {
        return Ret::U32(0);
    }
    Ret::U32(lookup_guest_data_symbol(&string::get(name)))
}

fn bundle_get_data_pointers_for_names(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (_bundle, names, table_address) = (args.u32(), object_to_host(args.u32()), args.u32());
    if table_address == 0 || names == 0 {
        return Ret::Void;
    }
    for (index, item) in collections::array_items(names).into_iter().enumerate() {
        let address = lookup_guest_data_symbol(&string::get(item));
        mem().write_u32(table_address + index as u32 * WORD_SIZE, address);
    }
    Ret::Void
}

fn bundle_get_function_pointer_for_name(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (_bundle, name) = (args.u32(), object_to_host(args.u32()));
    if name == 0 {
        return Ret::U32(0);
    }
    Ret::U32(lookup_guest_function_symbol(&string::get(name)))
}

fn bundle_get_function_pointers_for_names(_uc: &mut Uc, args: &mut Args) -> Ret {
    let (_bundle, names, table_address) = (args.u32(), object_to_host(args.u32()), args.u32());
    if table_address == 0 || names == 0 {
        return Ret::Void;
    }
    for (index, item) in collections::array_items(names).into_iter().enumerate() {
        let address = lookup_guest_function_symbol(&string::get(item));
        mem().write_u32(table_address + index as u32 * WORD_SIZE, address);
    }
    Ret::Void
}

fn error_create_with_user_info_keys_and_values(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, domain, code, keys_address, values_address, count) = (
        args.u32(),
        object_to_host(args.u32()),
        args.i32() as isize,
        args.u32(),
        args.u32(),
        args.i32().max(0) as usize,
    );
    type Create = unsafe extern "C" fn(usize, usize, isize, *const usize, *const usize, isize) -> usize;
    let Some(create) = host_fn!("CFErrorCreateWithUserInfoKeysAndValues": Create) else {
        return super::no_host_function(uc, "CFErrorCreateWithUserInfoKeysAndValues");
    };
    let keys: Vec<usize> = if keys_address == 0 {
        Vec::new()
    } else {
        (0..count)
            .map(|index| object_to_host(mem().read_u32(keys_address + index as u32 * WORD_SIZE)))
            .collect()
    };
    let values: Vec<usize> = if values_address == 0 {
        Vec::new()
    } else {
        (0..count)
            .map(|index| object_to_host(mem().read_u32(values_address + index as u32 * WORD_SIZE)))
            .collect()
    };
    let pair_count = keys.len().min(values.len());
    let keys_pointer = if pair_count == 0 {
        std::ptr::null()
    } else {
        keys.as_ptr()
    };
    let values_pointer = if pair_count == 0 {
        std::ptr::null()
    } else {
        values.as_ptr()
    };
    Ret::U32(object_to_guest(unsafe {
        create(0, domain, code, keys_pointer, values_pointer, pair_count as isize)
    }))
}

fn file_security_copy_access_control_list(uc: &mut Uc, args: &mut Args) -> Ret {
    let (security, out_address) = (object_to_host(args.u32()), args.u32());
    type CopyList = unsafe extern "C" fn(usize, *mut usize) -> bool;
    let Some(copy) = host_fn!("CFFileSecurityCopyAccessControlList": CopyList) else {
        return super::no_host_function(uc, "CFFileSecurityCopyAccessControlList");
    };
    let mut access_list = 0usize;
    let succeeded = unsafe { copy(security, &mut access_list) };
    if succeeded && out_address != 0 {
        mem().write_u32(out_address, access_list as u32);
    }
    Ret::U32(u32::from(succeeded))
}

fn file_security_set_access_control_list(uc: &mut Uc, args: &mut Args) -> Ret {
    let (security, access_list) = (object_to_host(args.u32()), args.u32() as usize);
    type SetList = unsafe extern "C" fn(usize, usize) -> bool;
    let Some(set) = host_fn!("CFFileSecuritySetAccessControlList": SetList) else {
        return super::no_host_function(uc, "CFFileSecuritySetAccessControlList");
    };
    Ret::U32(u32::from(unsafe { set(security, access_list) }))
}

fn string_get_characters_pointer(uc: &mut Uc, args: &mut Args) -> Ret {
    let text = object_to_host(args.u32());
    if text == 0 {
        return Ret::U32(0);
    }
    let Some(get_length) = host_fn!("CFStringGetLength": unsafe extern "C" fn(usize) -> isize) else {
        return super::no_host_function(uc, "CFStringGetLength");
    };
    let Some(get_pointer) = host_fn!("CFStringGetCharactersPtr": unsafe extern "C" fn(usize) -> *const u16) else {
        return super::no_host_function(uc, "CFStringGetCharactersPtr");
    };
    let host_pointer = unsafe { get_pointer(text) };
    if host_pointer.is_null() {
        return Ret::U32(0);
    }
    let length = unsafe { get_length(text) }.max(0) as usize;
    let guest_address = {
        let mut cache = utf16_guest_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let needs_allocation = cache.get(&text).is_none_or(|entry| entry.capacity_units < length);
        if needs_allocation {
            let byte_count = ((length + 1) as u32) * UTF16_UNIT_BYTES;
            let allocated = super::super::alloc_permanent(byte_count, UTF16_UNIT_BYTES);
            cache.insert(
                text,
                Utf16GuestBuffer {
                    guest_address: allocated,
                    capacity_units: length,
                },
            );
            allocated
        } else {
            cache[&text].guest_address
        }
    };
    for index in 0..length {
        mem().write_u16(guest_address + (index as u32) * UTF16_UNIT_BYTES, unsafe {
            *host_pointer.add(index)
        });
    }
    mem().write_u16(guest_address + (length as u32) * UTF16_UNIT_BYTES, 0);
    Ret::U32(guest_address)
}

fn string_get_list_of_available_encodings(uc: &mut Uc, _args: &mut Args) -> Ret {
    type GetList = unsafe extern "C" fn() -> *const u32;
    let Some(get_list) = host_fn!("CFStringGetListOfAvailableEncodings": GetList) else {
        return super::no_host_function(uc, "CFStringGetListOfAvailableEncodings");
    };
    let guest_address = *ENCODINGS_GUEST_ADDRESS.get_or_init(|| {
        let host_list = unsafe { get_list() };
        let mut values = Vec::new();
        if !host_list.is_null() {
            for index in 0..MAXIMUM_ENCODINGS_LIST {
                let encoding = unsafe { *host_list.add(index) };
                values.push(encoding);
                if encoding == INVALID_ENCODING {
                    break;
                }
            }
        }
        if values.last().copied() != Some(INVALID_ENCODING) {
            values.push(INVALID_ENCODING);
        }
        let cell = super::super::alloc_permanent((values.len() as u32) * WORD_SIZE, WORD_SIZE);
        for (index, encoding) in values.into_iter().enumerate() {
            mem().write_u32(cell + index as u32 * WORD_SIZE, encoding);
        }
        cell
    });
    Ret::U32(guest_address)
}

fn url_create_from_fs_ref(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, reference_address) = (args.u32(), args.u32());
    type Create = unsafe extern "C" fn(usize, *const u8) -> usize;
    let Some(create) = host_fn!("CFURLCreateFromFSRef": Create) else {
        return super::no_host_function(uc, "CFURLCreateFromFSRef");
    };
    Ret::U32(object_to_guest(unsafe {
        create(0, mem().host_or_null(reference_address))
    }))
}

fn url_get_fs_ref(uc: &mut Uc, args: &mut Args) -> Ret {
    let (url, reference_address) = (object_to_host(args.u32()), args.u32());
    type GetReference = unsafe extern "C" fn(usize, *mut u8) -> bool;
    let Some(get) = host_fn!("CFURLGetFSRef": GetReference) else {
        return super::no_host_function(uc, "CFURLGetFSRef");
    };
    Ret::U32(u32::from(unsafe { get(url, mem().host_or_null(reference_address)) }))
}
