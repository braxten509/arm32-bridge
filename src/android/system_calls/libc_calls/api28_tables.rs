//! Android API 28 network-interface, passwd/group enumeration, and reentrant group lookups.
//!
//! Used by `super::handler` to dispatch `getifaddrs`/`freeifaddrs`, `if_nameindex`/
//! `if_freenameindex`, `getgrgid_r`/`getgrnam_r`, `getgrent`/`setgrent`/`endgrent`, and
//! `getpwent`/`setpwent`/`endpwent`. Uses `super::system_tables` and `crate::engine::runtime`.
//!
//! Packs each `getifaddrs` chain and `if_nameindex` table into a single contiguous guest heap
//! block tracked in a live-pointer set so `freeifaddrs` / `if_freenameindex` always release all
//! nested strings and socket addresses cleanly.
//!
//! Main parts, in order: constants/registries and host FFI, `handler` dispatch, interface-table
//! serializers, and reentrant group writers.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use super::system_tables::{
    extract_group, extract_passwd, group_lookup_lock, write_static_group, write_static_passwd, GroupRecord,
};
use super::{failed, set_errno, sync_errno};
use crate::engine::memory::layout;
use crate::engine::runtime::{self, heap, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

const GUEST_IFADDRS_BYTES: u32 = 28;
const GUEST_IF_NAMEINDEX_BYTES: u32 = 8;
const HOST_GROUP_BUFFER_SIZE: usize = 8192;

fn live_interface_blocks() -> &'static Mutex<HashSet<u32>> {
    static BLOCKS: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    BLOCKS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn passwd_enum_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

extern "C" {
    fn getgrent() -> *mut libc::group;
    fn setgrent();
    fn endgrent();
    fn getpwent() -> *mut libc::passwd;
    fn setpwent();
    fn endpwent();
    fn getifaddrs(list_out: *mut *mut libc::ifaddrs) -> libc::c_int;
    fn freeifaddrs(list: *mut libc::ifaddrs);
}

/// Dispatches interface enumeration, passwd/group iteration, and reentrant group lookups.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "getifaddrs" => handler!(|uc, args| handle_getifaddrs(uc, args.u32())),
        "freeifaddrs" | "if_freenameindex" => handler!(|uc, args| {
            let address = args.u32();
            if address != 0
                && live_interface_blocks()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .remove(&address)
            {
                heap().free(address);
            }
            Ret::Void
        }),
        "if_nameindex" => handler!(|uc, args| handle_if_nameindex(uc)),
        "getgrgid_r" => handler!(|uc, args| {
            let (gid, group_out, buffer, buffer_length, result_out) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            handle_group_reentrant(Some(gid), 0, group_out, buffer, buffer_length, result_out)
        }),
        "getgrnam_r" => handler!(|uc, args| {
            let (name_address, group_out, buffer, buffer_length, result_out) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            handle_group_reentrant(None, name_address, group_out, buffer, buffer_length, result_out)
        }),
        "setgrent" => handler!(|uc, args| {
            let _guard = group_lookup_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            unsafe { setgrent() };
            Ret::Void
        }),
        "endgrent" => handler!(|uc, args| {
            let _guard = group_lookup_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            unsafe { endgrent() };
            Ret::Void
        }),
        "getgrent" => handler!(|uc, args| {
            let _guard = group_lookup_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            match extract_group(unsafe { getgrent() }) {
                Some(entry) => Ret::U32(write_static_group(&entry)),
                None => Ret::U32(0),
            }
        }),
        "setpwent" => handler!(|uc, args| {
            let _guard = passwd_enum_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            unsafe { setpwent() };
            Ret::Void
        }),
        "endpwent" => handler!(|uc, args| {
            let _guard = passwd_enum_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            unsafe { endpwent() };
            Ret::Void
        }),
        "getpwent" => handler!(|uc, args| {
            let _guard = passwd_enum_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            let pointer = unsafe { getpwent() };
            if pointer.is_null() {
                Ret::U32(0)
            } else {
                let record = extract_passwd(unsafe { &*pointer });
                Ret::U32(write_static_passwd(&record))
            }
        }),
        _ => None,
    }
}

struct CapturedInterface {
    name: Vec<u8>,
    flags: u32,
    address: Option<Vec<u8>>,
    netmask: Option<Vec<u8>>,
    peer_or_broadcast: Option<Vec<u8>>,
}

fn copy_host_sockaddr(pointer: *const libc::sockaddr) -> Option<Vec<u8>> {
    if pointer.is_null() {
        return None;
    }
    let family = unsafe { (*pointer).sa_family } as i32;
    let size = match family {
        libc::AF_INET => std::mem::size_of::<libc::sockaddr_in>(),
        libc::AF_INET6 => std::mem::size_of::<libc::sockaddr_in6>(),
        libc::AF_PACKET => std::mem::size_of::<libc::sockaddr_ll>(),
        _ => std::mem::size_of::<libc::sockaddr>(),
    };
    Some(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec())
}

fn handle_getifaddrs(uc: &Uc, out_pointer: u32) -> Ret {
    if !layout().mapped(out_pointer, u64::from(out_pointer) + 4) {
        return failed(uc, libc::EFAULT);
    }
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { getifaddrs(&mut head) } != 0 {
        sync_errno(uc);
        return Ret::U32(u32::MAX);
    }
    let mut items = Vec::new();
    let mut node = head;
    while !node.is_null() {
        let entry = unsafe { &*node };
        let name = if entry.ifa_name.is_null() {
            Vec::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr(entry.ifa_name) }.to_bytes().to_vec()
        };
        items.push(CapturedInterface {
            name,
            flags: entry.ifa_flags,
            address: copy_host_sockaddr(entry.ifa_addr),
            netmask: copy_host_sockaddr(entry.ifa_netmask),
            peer_or_broadcast: copy_host_sockaddr(entry.ifa_ifu),
        });
        node = entry.ifa_next;
    }
    unsafe { freeifaddrs(head) };
    if items.is_empty() {
        mem().write_u32(out_pointer, 0);
        return Ret::U32(0);
    }
    let mut total = items.len() as u32 * GUEST_IFADDRS_BYTES;
    for item in &items {
        total += item.name.len() as u32 + 1;
        total = (total + 3) & !3;
        for bytes in [&item.address, &item.netmask, &item.peer_or_broadcast]
            .into_iter()
            .flatten()
        {
            total += bytes.len() as u32;
            total = (total + 3) & !3;
        }
    }
    let block = heap().calloc(1, total);
    if block == 0 {
        return failed(uc, libc::ENOMEM);
    }
    let memory = mem();
    let mut cursor = block + items.len() as u32 * GUEST_IFADDRS_BYTES;
    let mut write_aligned = |bytes: &[u8], append_null: bool| -> u32 {
        let start = cursor;
        memory.write_bytes(start, bytes);
        cursor += bytes.len() as u32;
        if append_null {
            memory.write_u8(cursor, 0);
            cursor += 1;
        }
        cursor = (cursor + 3) & !3;
        start
    };
    for (index, item) in items.iter().enumerate() {
        let entry_address = block + index as u32 * GUEST_IFADDRS_BYTES;
        let next_address = if index + 1 < items.len() {
            block + (index as u32 + 1) * GUEST_IFADDRS_BYTES
        } else {
            0
        };
        let name_address = write_aligned(&item.name, true);
        let address_pointer = item.address.as_deref().map_or(0, |bytes| write_aligned(bytes, false));
        let netmask_pointer = item.netmask.as_deref().map_or(0, |bytes| write_aligned(bytes, false));
        let peer_pointer = item
            .peer_or_broadcast
            .as_deref()
            .map_or(0, |bytes| write_aligned(bytes, false));
        memory.write_u32(entry_address, next_address);
        memory.write_u32(entry_address + 4, name_address);
        memory.write_u32(entry_address + 8, item.flags);
        memory.write_u32(entry_address + 12, address_pointer);
        memory.write_u32(entry_address + 16, netmask_pointer);
        memory.write_u32(entry_address + 20, peer_pointer);
        memory.write_u32(entry_address + 24, 0);
    }
    live_interface_blocks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(block);
    memory.write_u32(out_pointer, block);
    Ret::U32(0)
}

fn handle_if_nameindex(uc: &Uc) -> Ret {
    let list = unsafe { libc::if_nameindex() };
    if list.is_null() {
        sync_errno(uc);
        return Ret::U32(0);
    }
    let mut items: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut cursor = list;
    loop {
        let entry = unsafe { &*cursor };
        if entry.if_index == 0 && entry.if_name.is_null() {
            break;
        }
        let name = if entry.if_name.is_null() {
            Vec::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr(entry.if_name) }.to_bytes().to_vec()
        };
        items.push((entry.if_index, name));
        cursor = unsafe { cursor.add(1) };
    }
    unsafe { libc::if_freenameindex(list) };
    let table_bytes = (items.len() as u32 + 1) * GUEST_IF_NAMEINDEX_BYTES;
    let text_bytes: u32 = items.iter().map(|(_, name)| name.len() as u32 + 1).sum();
    let block = heap().calloc(1, table_bytes + text_bytes);
    if block == 0 {
        set_errno(uc, libc::ENOMEM);
        return Ret::U32(0);
    }
    let memory = mem();
    let mut text_cursor = block + table_bytes;
    for (index, (interface_index, name)) in items.iter().enumerate() {
        let entry = block + index as u32 * GUEST_IF_NAMEINDEX_BYTES;
        memory.write_bytes(text_cursor, name);
        memory.write_u8(text_cursor + name.len() as u32, 0);
        memory.write_u32(entry, *interface_index);
        memory.write_u32(entry + 4, text_cursor);
        text_cursor += name.len() as u32 + 1;
    }
    let sentinel = block + items.len() as u32 * GUEST_IF_NAMEINDEX_BYTES;
    memory.write_u32(sentinel, 0);
    memory.write_u32(sentinel + 4, 0);
    live_interface_blocks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(block);
    Ret::U32(block)
}

fn handle_group_reentrant(
    gid: Option<u32>,
    name_address: u32,
    group_out: u32,
    buffer: u32,
    buffer_length: u32,
    result_out: u32,
) -> Ret {
    if result_out != 0 && layout().mapped(result_out, u64::from(result_out) + 4) {
        mem().write_u32(result_out, 0);
    }
    if group_out == 0 || buffer == 0 || result_out == 0 || (gid.is_none() && name_address == 0) {
        return Ret::U32(runtime::guest_errno(libc::EINVAL) as u32);
    }
    let fetched = match gid {
        Some(group_id) => fetch_group_reentrant_by_gid(group_id),
        None => fetch_group_reentrant_by_name(&mem().string(name_address)),
    };
    match fetched {
        Ok(Some(record)) => write_group_into(group_out, buffer, buffer_length, result_out, &record),
        Ok(None) => Ret::U32(0),
        Err(error) => Ret::U32(runtime::guest_errno(error) as u32),
    }
}

fn fetch_group_reentrant_by_gid(gid: u32) -> Result<Option<GroupRecord>, i32> {
    let mut entry: libc::group = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0u8; HOST_GROUP_BUFFER_SIZE];
    let mut found: *mut libc::group = std::ptr::null_mut();
    let status = unsafe {
        libc::getgrgid_r(
            gid as libc::gid_t,
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 {
        return Err(status);
    }
    Ok(extract_group(found))
}

fn fetch_group_reentrant_by_name(name: &str) -> Result<Option<GroupRecord>, i32> {
    let Ok(name_text) = std::ffi::CString::new(name) else {
        return Ok(None);
    };
    let mut entry: libc::group = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0u8; HOST_GROUP_BUFFER_SIZE];
    let mut found: *mut libc::group = std::ptr::null_mut();
    let status = unsafe {
        libc::getgrnam_r(
            name_text.as_ptr(),
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 {
        return Err(status);
    }
    Ok(extract_group(found))
}

fn write_group_into(group_out: u32, buffer: u32, buffer_length: u32, result_out: u32, record: &GroupRecord) -> Ret {
    let aligned_start = (buffer + 3) & !3;
    let end = buffer.saturating_add(buffer_length);
    let pointer_table_bytes = (record.members.len() as u32 + 1).saturating_mul(4);
    let member_text_bytes: usize = record.members.iter().map(|member| member.len() + 1).sum();
    let text_bytes = record.name.len() + 1 + record.password.len() + 1 + member_text_bytes;
    let needed_end = u64::from(aligned_start) + u64::from(pointer_table_bytes) + text_bytes as u64;
    if needed_end > u64::from(end) {
        return Ret::U32(runtime::guest_errno(libc::ERANGE) as u32);
    }
    let memory = mem();
    let list_start = aligned_start;
    let mut cursor = list_start + pointer_table_bytes;
    let mut write_field = |bytes: &[u8]| -> u32 {
        let start = cursor;
        memory.write_bytes(start, bytes);
        memory.write_u8(start + bytes.len() as u32, 0);
        cursor += bytes.len() as u32 + 1;
        start
    };
    let name_address = write_field(&record.name);
    let password_address = write_field(&record.password);
    for (index, member) in record.members.iter().enumerate() {
        let member_address = write_field(member);
        memory.write_u32(list_start + index as u32 * 4, member_address);
    }
    memory.write_u32(list_start + record.members.len() as u32 * 4, 0);
    memory.write_u32(group_out, name_address);
    memory.write_u32(group_out + 4, password_address);
    memory.write_u32(group_out + 8, record.gid);
    memory.write_u32(group_out + 12, list_start);
    memory.write_u32(result_out, group_out);
    Ret::U32(0)
}
