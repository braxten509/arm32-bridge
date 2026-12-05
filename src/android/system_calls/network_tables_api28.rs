//! Android API 28 network-database enumeration and reentrant host lookups (`gethost*_r`, `getprotoent`).
//!
//! Used by `super::network_tables::handler` to dispatch `getnetent`/`setnetent`/`endnetent`,
//! `getprotoent`/`setprotoent`/`endprotoent`, `sethostent`/`endhostent`, `gethostbyname2_r`,
//! and `gethostbyaddr_r`. Uses `super::network_tables` lookup helpers and `crate::engine::runtime`.
//!
//! Reuses the 32-bit `struct hostent` reentrant packer for both IPv4 and IPv6 lookups and falls
//! back to `BUILTIN_PROTOCOLS` when the host system has no `/etc/protocols` database.
//!
//! Main parts, in order: host FFI and protocol cursor, `handler` dispatch, and reentrant
//! `hostent` writers.

use std::sync::{Mutex, OnceLock};

use super::network_tables::{
    eai_to_h_errno, lookup_host_addresses, lookup_reverse_host_name, write_protoent, BUILTIN_PROTOCOLS, HOST_NOT_FOUND,
    NETDB_INTERNAL, NETDB_SUCCESS,
};
use crate::engine::memory::layout;
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

struct ProtocolCursor {
    host_active: bool,
    fallback_index: Option<usize>,
}

fn protocol_cursor() -> &'static Mutex<ProtocolCursor> {
    static CURSOR: OnceLock<Mutex<ProtocolCursor>> = OnceLock::new();
    CURSOR.get_or_init(|| {
        Mutex::new(ProtocolCursor {
            host_active: false,
            fallback_index: None,
        })
    })
}

extern "C" {
    fn getprotoent() -> *mut libc::protoent;
    fn setprotoent(stay_open: libc::c_int);
    fn endprotoent();
}

/// Dispatches network/protocol/host enumeration and reentrant `gethostbyname2_r` / `gethostbyaddr_r`.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // Android bionic returns NULL for network/host enumeration and treats set/end as no-ops.
        "getnetent" => handler!(|uc, args| Ret::U32(0)),
        "setnetent" | "endnetent" | "sethostent" | "endhostent" => handler!(|uc, args| Ret::Void),
        "setprotoent" => handler!(|uc, args| {
            let stay_open = args.i32();
            let mut state = protocol_cursor().lock().unwrap_or_else(|poison| poison.into_inner());
            unsafe { setprotoent(stay_open) };
            state.host_active = false;
            state.fallback_index = None;
            Ret::Void
        }),
        "endprotoent" => handler!(|uc, args| {
            let mut state = protocol_cursor().lock().unwrap_or_else(|poison| poison.into_inner());
            unsafe { endprotoent() };
            state.host_active = false;
            state.fallback_index = None;
            Ret::Void
        }),
        "getprotoent" => handler!(|uc, args| Ret::U32(next_protocol_entry())),
        "gethostbyname2_r" => handler!(|uc, args| {
            let (name_address, family, result_struct, buffer, buffer_length, out_pointer, h_errno_out) = (
                args.u32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            handle_gethostbyname2_reentrant(
                uc,
                name_address,
                family,
                result_struct,
                buffer,
                buffer_length,
                out_pointer,
                h_errno_out,
            )
        }),
        "gethostbyaddr_r" => handler!(|uc, args| {
            let (address, length, family, result_struct, buffer, buffer_length, out_pointer, h_errno_out) = (
                args.u32(),
                args.u32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            handle_gethostbyaddr_reentrant(
                uc,
                address,
                length,
                family,
                result_struct,
                buffer,
                buffer_length,
                out_pointer,
                h_errno_out,
            )
        }),
        _ => None,
    }
}

fn next_protocol_entry() -> u32 {
    let mut state = protocol_cursor().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(index) = state.fallback_index {
        let Some(&(name, number)) = BUILTIN_PROTOCOLS.get(index) else {
            return 0;
        };
        state.fallback_index = Some(index + 1);
        return write_protoent(name.as_bytes(), number);
    }
    let found = unsafe { getprotoent() };
    if !found.is_null() {
        state.host_active = true;
        let entry = unsafe { &*found };
        let name = if entry.p_name.is_null() {
            Vec::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr(entry.p_name) }.to_bytes().to_vec()
        };
        return write_protoent(&name, entry.p_proto);
    }
    if !state.host_active {
        let Some(&(name, number)) = BUILTIN_PROTOCOLS.first() else {
            return 0;
        };
        state.fallback_index = Some(1);
        return write_protoent(name.as_bytes(), number);
    }
    0
}

#[allow(clippy::too_many_arguments)]
fn handle_gethostbyname2_reentrant(
    uc: &Uc,
    name_address: u32,
    family: i32,
    result_struct: u32,
    buffer: u32,
    buffer_length: u32,
    out_pointer: u32,
    h_errno_out: u32,
) -> Ret {
    if out_pointer != 0 && layout().mapped(out_pointer, u64::from(out_pointer) + 4) {
        mem().write_u32(out_pointer, 0);
    }
    if name_address == 0 || result_struct == 0 || buffer == 0 {
        return Ret::U32(runtime::guest_errno(libc::EINVAL) as u32);
    }
    let address_size = match family {
        libc::AF_INET => 4u32,
        libc::AF_INET6 => 16u32,
        _ => {
            if h_errno_out != 0 {
                mem().write_u32(h_errno_out, NETDB_INTERNAL as u32);
            }
            return Ret::U32(runtime::guest_errno(libc::EAFNOSUPPORT) as u32);
        }
    };
    let name_bytes = mem().null_terminated(name_address).to_bytes().to_vec();
    let (addresses, error) = lookup_host_addresses(name_bytes.clone(), family);
    if addresses.is_empty() {
        let host_error = eai_to_h_errno(error);
        if h_errno_out != 0 {
            mem().write_u32(h_errno_out, host_error as u32);
        }
        return Ret::U32(if host_error == HOST_NOT_FOUND {
            0
        } else {
            host_error as u32
        });
    }
    pack_reentrant_hostent(
        uc,
        &name_bytes,
        family,
        address_size,
        &addresses,
        result_struct,
        buffer,
        buffer_length,
        out_pointer,
        h_errno_out,
    )
}

#[allow(clippy::too_many_arguments)]
fn handle_gethostbyaddr_reentrant(
    uc: &Uc,
    address: u32,
    length: u32,
    family: i32,
    result_struct: u32,
    buffer: u32,
    buffer_length: u32,
    out_pointer: u32,
    h_errno_out: u32,
) -> Ret {
    if out_pointer != 0 && layout().mapped(out_pointer, u64::from(out_pointer) + 4) {
        mem().write_u32(out_pointer, 0);
    }
    if address == 0 || result_struct == 0 || buffer == 0 {
        return Ret::U32(runtime::guest_errno(libc::EINVAL) as u32);
    }
    let expected = match family {
        libc::AF_INET => 4u32,
        libc::AF_INET6 => 16u32,
        _ => {
            if h_errno_out != 0 {
                mem().write_u32(h_errno_out, NETDB_INTERNAL as u32);
            }
            return Ret::U32(runtime::guest_errno(libc::EAFNOSUPPORT) as u32);
        }
    };
    if length != expected {
        if h_errno_out != 0 {
            mem().write_u32(h_errno_out, NETDB_INTERNAL as u32);
        }
        return Ret::U32(runtime::guest_errno(libc::EINVAL) as u32);
    }
    let raw = mem().bytes(address, expected as usize).to_vec();
    let (status, resolved_name) = lookup_reverse_host_name(raw.clone(), family);
    if status != 0 || resolved_name.is_empty() {
        let host_error = eai_to_h_errno(status);
        if h_errno_out != 0 {
            mem().write_u32(h_errno_out, host_error as u32);
        }
        return Ret::U32(if host_error == HOST_NOT_FOUND {
            0
        } else {
            host_error as u32
        });
    }
    pack_reentrant_hostent(
        uc,
        &resolved_name,
        family,
        expected,
        &[raw],
        result_struct,
        buffer,
        buffer_length,
        out_pointer,
        h_errno_out,
    )
}

#[allow(clippy::too_many_arguments)]
fn pack_reentrant_hostent(
    uc: &Uc,
    name_bytes: &[u8],
    family: i32,
    address_size: u32,
    addresses: &[Vec<u8>],
    result_struct: u32,
    buffer: u32,
    buffer_length: u32,
    out_pointer: u32,
    h_errno_out: u32,
) -> Ret {
    let start = (buffer + 3) & !3;
    let end = buffer.saturating_add(buffer_length);
    let aliases_address = start;
    let address_list = aliases_address + 4;
    let address_bytes = address_list + (addresses.len() as u32 + 1) * 4;
    let name_storage = address_bytes + addresses.len() as u32 * address_size;
    let needed_end = u64::from(name_storage) + name_bytes.len() as u64 + 1;
    if needed_end > u64::from(end) {
        if h_errno_out != 0 {
            mem().write_u32(h_errno_out, NETDB_INTERNAL as u32);
        }
        let guest_erange = runtime::guest_errno(libc::ERANGE) as u32;
        mem().write_u32(uc.get_data().errno_slot, guest_erange);
        return Ret::U32(guest_erange);
    }
    let memory = mem();
    memory.write_u32(aliases_address, 0);
    for (index, address) in addresses.iter().enumerate() {
        let slot = address_bytes + index as u32 * address_size;
        memory.write_bytes(slot, &address[..address.len().min(address_size as usize)]);
        memory.write_u32(address_list + index as u32 * 4, slot);
    }
    memory.write_u32(address_list + addresses.len() as u32 * 4, 0);
    memory.write_bytes(name_storage, name_bytes);
    memory.write_u8(name_storage + name_bytes.len() as u32, 0);
    memory.write_u32(result_struct, name_storage);
    memory.write_u32(result_struct + 4, aliases_address);
    memory.write_u32(result_struct + 8, family as u32);
    memory.write_u32(result_struct + 12, address_size);
    memory.write_u32(result_struct + 16, address_list);
    if h_errno_out != 0 {
        memory.write_u32(h_errno_out, NETDB_SUCCESS as u32);
    }
    if out_pointer != 0 {
        memory.write_u32(out_pointer, result_struct);
    }
    Ret::U32(0)
}
