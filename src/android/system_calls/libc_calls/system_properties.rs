//! Android system property lookups, enumeration, writes, and change waits.
//!
//! Used by `super::handler` and `super::process_time`. Uses `super::host_text` and
//! `crate::engine::runtime`.
//!
//! Wraps opaque 64-bit Android `prop_info` pointers in stable 32-bit guest slots so 32-bit
//! callers can pass them to `__system_property_read`, `__system_property_serial`, and
//! `__system_property_foreach`. On non-Android hosts, falls back to an in-memory store seeded
//! with basic Android API 21 defaults.
//!
//! Main parts, in order: constants and store state, Android host FFI, `property_get`,
//! `handler` dispatch, and property slot/read/write helpers.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};
#[cfg(not(target_os = "android"))]
use std::time::Duration;

#[cfg(target_os = "android")]
use super::host_text;
use crate::engine::runtime::{self, call_guest, mem, shared, without_gil, ArgSource, Handler, Ret};
use crate::handler;

const PROPERTY_VALUE_MAX: usize = 92;
const PROPERTY_NAME_LEGACY_MAX: usize = 32;
const PROPERTY_NAME_CAPACITY: usize = 96;
#[cfg(target_os = "android")]
const HOST_NAME_BUFFER_SIZE: usize = 512;
const GUEST_PROPERTY_INFO_SIZE: u32 = 4 + PROPERTY_VALUE_MAX as u32 + PROPERTY_NAME_CAPACITY as u32;

#[derive(Clone)]
struct PropertyRecord {
    name: String,
    value: String,
    serial: u32,
    guest_address: u32,
    #[cfg(target_os = "android")]
    host_pointer: usize,
}

#[derive(Default)]
struct PropertyStore {
    initialized: bool,
    #[cfg(not(target_os = "android"))]
    global_serial: u32,
    records: Vec<PropertyRecord>,
    by_name: HashMap<String, usize>,
    by_guest: HashMap<u32, usize>,
}

fn property_store() -> &'static (Mutex<PropertyStore>, Condvar) {
    static STORE: OnceLock<(Mutex<PropertyStore>, Condvar)> = OnceLock::new();
    STORE.get_or_init(|| (Mutex::new(PropertyStore::default()), Condvar::new()))
}

#[cfg(target_os = "android")]
extern "C" {
    fn __system_property_get(name: *const libc::c_char, value: *mut libc::c_char) -> libc::c_int;
    fn __system_property_find(name: *const libc::c_char) -> *const libc::c_void;
    fn __system_property_find_nth(index: libc::c_uint) -> *const libc::c_void;
    fn __system_property_read(
        info: *const libc::c_void,
        name: *mut libc::c_char,
        value: *mut libc::c_char,
    ) -> libc::c_int;
    fn __system_property_foreach(
        callback: extern "C" fn(*const libc::c_void, *mut libc::c_void),
        cookie: *mut libc::c_void,
    ) -> libc::c_int;
    fn __system_property_serial(info: *const libc::c_void) -> u32;
    fn __system_property_set(name: *const libc::c_char, value: *const libc::c_char) -> libc::c_int;
    fn __system_property_wait_any(old_serial: u32) -> u32;
    fn __system_property_area_serial() -> u32;
    fn __system_property_wait(
        info: *const libc::c_void,
        old_serial: u32,
        new_serial_out: *mut u32,
        relative_timeout: *const libc::timespec,
    ) -> bool;
}

/// Reads an Android system property by name into `value_address`, returning its byte length.
pub(super) fn property_get(name_address: u32, value_address: u32) -> Ret {
    if name_address == 0 || value_address == 0 {
        return Ret::U32(0);
    }
    #[cfg(target_os = "android")]
    {
        let length = unsafe { __system_property_get(host_text(name_address), host_text(value_address)) };
        Ret::U32(length.max(0) as u32)
    }
    #[cfg(not(target_os = "android"))]
    {
        let name = mem().string(name_address);
        let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
        ensure_pc_defaults(&mut store);
        if let Some(&index) = store.by_name.get(&name) {
            let bytes = store.records[index].value.as_bytes();
            let copy_length = bytes.len().min(PROPERTY_VALUE_MAX - 1);
            let memory = mem();
            memory.write_bytes(value_address, &bytes[..copy_length]);
            memory.write_u8(value_address + copy_length as u32, 0);
            return Ret::U32(copy_length as u32);
        }
        mem().write_u8(value_address, 0);
        Ret::U32(0)
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__system_property_find" => handler!(|uc, args| {
            let name_address = args.u32();
            if name_address == 0 {
                return Ret::U32(0);
            }
            Ret::U32(property_find(&mem().string(name_address)))
        }),
        "__system_property_find_nth" => handler!(|uc, args| Ret::U32(property_find_nth(args.u32()))),
        "__system_property_read" => handler!(|uc, args| {
            let (info_address, name_out, value_out) = (args.u32(), args.u32(), args.u32());
            Ret::U32(property_read(info_address, name_out, value_out) as u32)
        }),
        "__system_property_foreach" => handler!(|uc, args| {
            let (callback, cookie) = (args.u32(), args.u32());
            if callback == 0 {
                return Ret::U32(u32::MAX);
            }
            let handles = collect_all_property_handles();
            for handle in handles {
                if call_guest(uc, callback, &[handle, cookie]).is_err() {
                    return Ret::U32(u32::MAX);
                }
            }
            Ret::U32(0)
        }),
        "__system_property_serial" => handler!(|uc, args| Ret::U32(property_serial(args.u32()))),
        "__system_property_area_serial" => handler!(|uc, args| Ret::U32(property_area_serial())),
        "__system_property_read_callback" => handler!(|uc, args| {
            let (info_address, callback, cookie) = (args.u32(), args.u32(), args.u32());
            if info_address == 0 || callback == 0 {
                return Ret::Void;
            }
            if let Some((name, value, serial)) = property_snapshot(info_address) {
                let name_guest = runtime::heap().strdup(name.as_bytes());
                let value_guest = runtime::heap().strdup(value.as_bytes());
                if name_guest != 0 && value_guest != 0 {
                    let _ = call_guest(uc, callback, &[cookie, name_guest, value_guest, serial]);
                }
                if value_guest != 0 {
                    runtime::heap().free(value_guest);
                }
                if name_guest != 0 {
                    runtime::heap().free(name_guest);
                }
            }
            Ret::Void
        }),
        "__system_property_wait" => handler!(|uc, args| {
            let (info_address, old_serial, new_serial_out, timeout_address) =
                (args.u32(), args.u32(), args.u32(), args.u32());
            let timeout = (timeout_address != 0).then(|| libc::timespec {
                tv_sec: mem().read_u32(timeout_address) as i32 as libc::time_t,
                tv_nsec: mem().read_u32(timeout_address + 4) as i32 as libc::c_long,
            });
            let (changed, new_serial) = property_wait(info_address, old_serial, timeout);
            if changed && new_serial_out != 0 {
                mem().write_u32(new_serial_out, new_serial);
            }
            Ret::U32(u32::from(changed))
        }),
        "__system_property_set" => handler!(|uc, args| {
            let (name_address, value_address) = (args.u32(), args.u32());
            if name_address == 0 || value_address == 0 {
                return Ret::U32(u32::MAX);
            }
            let name = mem().string(name_address);
            let value = mem().string(value_address);
            Ret::U32(property_set(&name, &value) as u32)
        }),
        "__system_property_wait_any" => handler!(|uc, args| {
            let old_serial = args.u32();
            #[cfg(target_os = "android")]
            {
                Ret::U32(without_gil(move || unsafe { __system_property_wait_any(old_serial) }))
            }
            #[cfg(not(target_os = "android"))]
            {
                let serial = without_gil(move || {
                    let (lock, ready) = property_store();
                    let mut store = lock.lock().unwrap_or_else(|poison| poison.into_inner());
                    ensure_pc_defaults(&mut store);
                    while store.global_serial == old_serial {
                        store = ready.wait(store).unwrap_or_else(|poison| poison.into_inner());
                    }
                    store.global_serial
                });
                Ret::U32(serial)
            }
        }),
        _ => None,
    }
}

fn ensure_pc_defaults(store: &mut PropertyStore) {
    if store.initialized {
        return;
    }
    store.initialized = true;
    #[cfg(not(target_os = "android"))]
    {
        for (key, value) in [
            ("ro.build.version.sdk", "21"),
            ("ro.build.version.release", "5.0"),
            ("ro.product.cpu.abi", "armeabi-v7a"),
            ("ro.product.cpu.abilist", "armeabi-v7a,armeabi"),
        ] {
            upsert_property_record(store, key, value, 1);
        }
    }
}

fn write_guest_property_slot(address: u32, name: &str, value: &str, serial: u32) {
    let memory = mem();
    memory.write_u32(address, serial);
    let value_bytes = value.as_bytes();
    let value_length = value_bytes.len().min(PROPERTY_VALUE_MAX - 1);
    memory.write_bytes(address + 4, &value_bytes[..value_length]);
    memory.write_u8(address + 4 + value_length as u32, 0);
    let name_bytes = name.as_bytes();
    let name_length = name_bytes.len().min(PROPERTY_NAME_CAPACITY - 1);
    memory.write_bytes(address + 4 + PROPERTY_VALUE_MAX as u32, &name_bytes[..name_length]);
    memory.write_u8(address + 4 + PROPERTY_VALUE_MAX as u32 + name_length as u32, 0);
}

fn upsert_property_record(
    store: &mut PropertyStore,
    name: &str,
    value: &str,
    serial: u32,
    #[cfg(target_os = "android")] host_pointer: usize,
) -> u32 {
    if let Some(&index) = store.by_name.get(name) {
        let record = &mut store.records[index];
        record.value = value.to_string();
        record.serial = serial;
        #[cfg(target_os = "android")]
        if host_pointer != 0 {
            record.host_pointer = host_pointer;
        }
        write_guest_property_slot(record.guest_address, &record.name, &record.value, record.serial);
        return record.guest_address;
    }
    let guest_address = shared().misc_alloc(GUEST_PROPERTY_INFO_SIZE, 4);
    write_guest_property_slot(guest_address, name, value, serial);
    let index = store.records.len();
    store.records.push(PropertyRecord {
        name: name.to_string(),
        value: value.to_string(),
        serial,
        guest_address,
        #[cfg(target_os = "android")]
        host_pointer,
    });
    store.by_name.insert(name.to_string(), index);
    store.by_guest.insert(guest_address, index);
    guest_address
}

fn property_find(name: &str) -> u32 {
    #[cfg(target_os = "android")]
    {
        if let Ok(name_text) = std::ffi::CString::new(name) {
            let host = unsafe { __system_property_find(name_text.as_ptr()) };
            if !host.is_null() {
                let mut value_buffer = [0u8; PROPERTY_VALUE_MAX];
                let length =
                    unsafe { __system_property_read(host, std::ptr::null_mut(), value_buffer.as_mut_ptr().cast()) };
                let serial = unsafe { __system_property_serial(host) };
                let value_length = length.clamp(0, PROPERTY_VALUE_MAX as i32 - 1) as usize;
                let value = String::from_utf8_lossy(&value_buffer[..value_length]).into_owned();
                let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
                return upsert_property_record(&mut store, name, &value, serial, host as usize);
            }
        }
        0
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
        ensure_pc_defaults(&mut store);
        store
            .by_name
            .get(name)
            .map_or(0, |&index| store.records[index].guest_address)
    }
}

fn property_find_nth(index: u32) -> u32 {
    #[cfg(target_os = "android")]
    {
        let host = unsafe { __system_property_find_nth(index) };
        if !host.is_null() {
            let mut name_buffer = [0u8; HOST_NAME_BUFFER_SIZE];
            let mut value_buffer = [0u8; PROPERTY_VALUE_MAX];
            let length = unsafe {
                __system_property_read(host, name_buffer.as_mut_ptr().cast(), value_buffer.as_mut_ptr().cast())
            };
            let serial = unsafe { __system_property_serial(host) };
            let name_end = name_buffer
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(name_buffer.len());
            let name = String::from_utf8_lossy(&name_buffer[..name_end]).into_owned();
            let value_length = length.clamp(0, PROPERTY_VALUE_MAX as i32 - 1) as usize;
            let value = String::from_utf8_lossy(&value_buffer[..value_length]).into_owned();
            let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
            return upsert_property_record(&mut store, &name, &value, serial, host as usize);
        }
        0
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
        ensure_pc_defaults(&mut store);
        store
            .records
            .get(index as usize)
            .map_or(0, |record| record.guest_address)
    }
}

fn property_read(info_address: u32, name_out: u32, value_out: u32) -> i32 {
    if info_address == 0 {
        return 0;
    }
    let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
    ensure_pc_defaults(&mut store);
    let Some(&index) = store.by_guest.get(&info_address) else {
        return 0;
    };
    #[cfg(target_os = "android")]
    if store.records[index].host_pointer != 0 {
        let host = store.records[index].host_pointer as *const libc::c_void;
        let mut value_buffer = [0u8; PROPERTY_VALUE_MAX];
        let length = unsafe { __system_property_read(host, std::ptr::null_mut(), value_buffer.as_mut_ptr().cast()) };
        let serial = unsafe { __system_property_serial(host) };
        let value_length = length.clamp(0, PROPERTY_VALUE_MAX as i32 - 1) as usize;
        store.records[index].value = String::from_utf8_lossy(&value_buffer[..value_length]).into_owned();
        store.records[index].serial = serial;
        write_guest_property_slot(
            store.records[index].guest_address,
            &store.records[index].name,
            &store.records[index].value,
            serial,
        );
    }
    let record = &store.records[index];
    let memory = mem();
    if name_out != 0 {
        let bytes = record.name.as_bytes();
        let copy_name_length = bytes.len().min(PROPERTY_NAME_LEGACY_MAX - 1);
        memory.write_bytes(name_out, &bytes[..copy_name_length]);
        memory.write_u8(name_out + copy_name_length as u32, 0);
    }
    let value_bytes = record.value.as_bytes();
    let copy_length = value_bytes.len().min(PROPERTY_VALUE_MAX - 1);
    if value_out != 0 {
        memory.write_bytes(value_out, &value_bytes[..copy_length]);
        memory.write_u8(value_out + copy_length as u32, 0);
    }
    copy_length as i32
}

fn property_serial(info_address: u32) -> u32 {
    if info_address == 0 {
        return u32::MAX;
    }
    let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
    ensure_pc_defaults(&mut store);
    let Some(&index) = store.by_guest.get(&info_address) else {
        return u32::MAX;
    };
    #[cfg(target_os = "android")]
    if store.records[index].host_pointer != 0 {
        let host = store.records[index].host_pointer as *const libc::c_void;
        let serial = unsafe { __system_property_serial(host) };
        store.records[index].serial = serial;
        mem().write_u32(info_address, serial);
        return serial;
    }
    store.records[index].serial
}

fn property_set(name: &str, value: &str) -> i32 {
    if name.is_empty() || value.len() >= PROPERTY_VALUE_MAX {
        return -1;
    }
    #[cfg(target_os = "android")]
    {
        if let (Ok(name_text), Ok(value_text)) = (std::ffi::CString::new(name), std::ffi::CString::new(value)) {
            let status = unsafe { __system_property_set(name_text.as_ptr(), value_text.as_ptr()) };
            if status != 0 {
                return status;
            }
            let _ = property_find(name);
            return 0;
        }
        -1
    }
    #[cfg(not(target_os = "android"))]
    {
        let (lock, ready) = property_store();
        let mut store = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        ensure_pc_defaults(&mut store);
        store.global_serial = store.global_serial.wrapping_add(1).max(1);
        let next_serial = store.global_serial;
        upsert_property_record(&mut store, name, value, next_serial);
        ready.notify_all();
        0
    }
}

fn collect_all_property_handles() -> Vec<u32> {
    #[cfg(target_os = "android")]
    {
        extern "C" fn collect_trampoline(info: *const libc::c_void, cookie: *mut libc::c_void) {
            if info.is_null() || cookie.is_null() {
                return;
            }
            let collected = unsafe { &mut *(cookie as *mut Vec<(String, String, u32, usize)>) };
            let mut name_buffer = [0u8; HOST_NAME_BUFFER_SIZE];
            let mut value_buffer = [0u8; PROPERTY_VALUE_MAX];
            let length = unsafe {
                __system_property_read(info, name_buffer.as_mut_ptr().cast(), value_buffer.as_mut_ptr().cast())
            };
            let serial = unsafe { __system_property_serial(info) };
            let name_end = name_buffer
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(name_buffer.len());
            let name = String::from_utf8_lossy(&name_buffer[..name_end]).into_owned();
            let value_length = length.clamp(0, PROPERTY_VALUE_MAX as i32 - 1) as usize;
            let value = String::from_utf8_lossy(&value_buffer[..value_length]).into_owned();
            collected.push((name, value, serial, info as usize));
        }
        let mut raw: Vec<(String, String, u32, usize)> = Vec::new();
        unsafe {
            __system_property_foreach(collect_trampoline, std::ptr::from_mut(&mut raw).cast());
        }
        let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
        raw.into_iter()
            .map(|(name, value, serial, host)| upsert_property_record(&mut store, &name, &value, serial, host))
            .collect()
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
        ensure_pc_defaults(&mut store);
        store.records.iter().map(|record| record.guest_address).collect()
    }
}

fn property_area_serial() -> u32 {
    #[cfg(target_os = "android")]
    {
        unsafe { __system_property_area_serial() }
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
        ensure_pc_defaults(&mut store);
        store.global_serial
    }
}

fn property_snapshot(info_address: u32) -> Option<(String, String, u32)> {
    let mut store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
    ensure_pc_defaults(&mut store);
    let &index = store.by_guest.get(&info_address)?;
    #[cfg(target_os = "android")]
    if store.records[index].host_pointer != 0 {
        let host = store.records[index].host_pointer as *const libc::c_void;
        let mut value_buffer = [0u8; PROPERTY_VALUE_MAX];
        let length = unsafe { __system_property_read(host, std::ptr::null_mut(), value_buffer.as_mut_ptr().cast()) };
        let serial = unsafe { __system_property_serial(host) };
        let value_length = length.clamp(0, PROPERTY_VALUE_MAX as i32 - 1) as usize;
        store.records[index].value = String::from_utf8_lossy(&value_buffer[..value_length]).into_owned();
        store.records[index].serial = serial;
        write_guest_property_slot(
            store.records[index].guest_address,
            &store.records[index].name,
            &store.records[index].value,
            serial,
        );
    }
    let record = &store.records[index];
    Some((record.name.clone(), record.value.clone(), record.serial))
}

fn property_wait(info_address: u32, old_serial: u32, timeout: Option<libc::timespec>) -> (bool, u32) {
    #[cfg(target_os = "android")]
    {
        let host_pointer = if info_address == 0 {
            0usize
        } else {
            let store = property_store().0.lock().unwrap_or_else(|poison| poison.into_inner());
            let Some(&index) = store.by_guest.get(&info_address) else {
                return (false, old_serial);
            };
            store.records[index].host_pointer
        };
        without_gil(move || {
            let mut new_serial = old_serial;
            let timeout_pointer = timeout.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
            let ok = unsafe {
                __system_property_wait(
                    host_pointer as *const libc::c_void,
                    old_serial,
                    &mut new_serial,
                    timeout_pointer,
                )
            };
            (ok, new_serial)
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        let wait_duration = timeout.map(|spec| Duration::new(spec.tv_sec.max(0) as u64, spec.tv_nsec.max(0) as u32));
        without_gil(move || {
            let (lock, ready) = property_store();
            let mut store = lock.lock().unwrap_or_else(|poison| poison.into_inner());
            ensure_pc_defaults(&mut store);
            let current_serial = |state: &PropertyStore| -> Option<u32> {
                if info_address == 0 {
                    Some(state.global_serial)
                } else {
                    state
                        .by_guest
                        .get(&info_address)
                        .map(|&index| state.records[index].serial)
                }
            };
            loop {
                let Some(serial) = current_serial(&store) else {
                    return (false, old_serial);
                };
                if serial != old_serial {
                    return (true, serial);
                }
                match wait_duration {
                    Some(duration) => {
                        let (next_store, outcome) = ready
                            .wait_timeout(store, duration)
                            .unwrap_or_else(|poison| poison.into_inner());
                        store = next_store;
                        if outcome.timed_out() {
                            let final_serial = current_serial(&store).unwrap_or(old_serial);
                            return (final_serial != old_serial, final_serial);
                        }
                    }
                    None => {
                        store = ready.wait(store).unwrap_or_else(|poison| poison.into_inner());
                    }
                }
            }
        })
    }
}
