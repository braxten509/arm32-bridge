//! Network database lookup tables (`gethost*`, `getserv*`, `getproto*`, `getnet*`, `herror`, `nsdispatch`).
//!
//! Used by `super::sockets::handler` to resolve host, service, protocol, and network entries
//! into 32-bit Android `hostent`, `servent`, and `protoent` structures. Uses `super::sockets`
//! struct writers and `crate::engine::runtime`.
//!
//! Blocking DNS lookups release the guest lock via `without_gil`. Built-in protocol fallbacks
//! cover Android systems without `/etc/protocols`, while `getnet*` and `gethostent` match
//! bionic's null behavior.
//!
//! Main parts, in order: constants and external C bindings, `handler` dispatch, host/protocol
//! lookup helpers, and NetBSD-compatible `nsdispatch`.

use super::sockets::{pointer, write_hostent_family, write_servent};
use crate::engine::runtime::{self, call_guest, mem, shared, without_gil, ArgSource, GuestCpu, Handler, Ret, Uc, SP};
use crate::handler;

pub(super) const NETDB_INTERNAL: i32 = -1;
pub(super) const NETDB_SUCCESS: i32 = 0;
pub(super) const HOST_NOT_FOUND: i32 = 1;
const TRY_AGAIN: i32 = 2;
const NO_RECOVERY: i32 = 3;
const NO_DATA: i32 = 4;

const NS_UNAVAIL: u32 = 2;
const NS_NOTFOUND: u32 = 4;
const NS_FORCEALL: u32 = 0x100;
const GUEST_ENOSPC: u32 = 28;
const PROTOENT_ALIASES: u32 = 12;
const PROTOENT_NAME: u32 = 16;
const PROTOENT_NAME_SIZE: u32 = 64;
const HOSTENT_MAX_ADDRESSES: usize = 16;

pub(super) const BUILTIN_PROTOCOLS: &[(&str, i32)] = &[
    ("ip", 0),
    ("icmp", 1),
    ("igmp", 2),
    ("ipencap", 4),
    ("tcp", 6),
    ("egp", 8),
    ("udp", 17),
    ("ipv6", 41),
    ("gre", 47),
    ("esp", 50),
    ("ah", 51),
    ("ipv6-icmp", 58),
    ("icmpv6", 58),
    ("sctp", 132),
    ("udplite", 136),
    ("raw", 255),
];

extern "C" {
    fn getservent() -> *mut libc::servent;
    fn setservent(stayopen: libc::c_int);
    fn endservent();
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "gethostbyname2" => handler!(|uc, args| {
            let (name_address, family) = (args.u32(), args.i32());
            handle_gethostbyname2(uc, name_address, family)
        }),
        "gethostbyname_r" => handler!(|uc, args| {
            let (name_address, result_struct, buffer, buffer_len, out_pointer, h_errno_out) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            handle_gethostbyname_reentrant(
                name_address,
                result_struct,
                buffer,
                buffer_len,
                out_pointer,
                h_errno_out,
            )
        }),
        "gethostbyaddr" => handler!(|uc, args| {
            let (address, length, family) = (args.u32(), args.u32(), args.i32());
            handle_gethostbyaddr(uc, address, length, family)
        }),
        // Android bionic documents gethostent / getnetby* as always returning NULL.
        "gethostent" | "getnetbyname" | "getnetbyaddr" => handler!(|uc, args| Ret::U32(0)),
        "hstrerror" => handler!(|uc, args| {
            let code = args.i32();
            let message = host_error_message(code);
            Ret::U32(shared().cached_cstr(format!("hstrerror:{code}"), message))
        }),
        "herror" => handler!(|uc, args| {
            let prefix_address = args.u32();
            let code = mem().read_u32(uc.get_data().errno_slot + runtime::H_ERRNO_OFFSET) as i32;
            let message = host_error_message(code);
            let line = if prefix_address != 0 {
                let prefix = mem().string(prefix_address);
                if prefix.is_empty() {
                    format!("{message}\n")
                } else {
                    format!("{prefix}: {message}\n")
                }
            } else {
                format!("{message}\n")
            };
            unsafe {
                libc::write(2, line.as_ptr().cast(), line.len());
            }
            Ret::Void
        }),
        "getservbyname" => handler!(|uc, args| {
            let (service_address, protocol_address) = (args.u32(), args.u32());
            if service_address == 0 {
                return Ret::U32(0);
            }
            let found =
                unsafe { libc::getservbyname(pointer(service_address).cast(), pointer(protocol_address).cast()) };
            Ret::U32(copy_host_servent(found))
        }),
        "getservent" => handler!(|uc, args| {
            let found = unsafe { getservent() };
            Ret::U32(copy_host_servent(found))
        }),
        "setservent" => handler!(|uc, args| {
            unsafe { setservent(args.i32()) };
            Ret::Void
        }),
        "endservent" => handler!(|uc, args| {
            unsafe { endservent() };
            Ret::Void
        }),
        "getprotobyname" => handler!(|uc, args| {
            let name_address = args.u32();
            if name_address == 0 {
                return Ret::U32(0);
            }
            let found = unsafe { libc::getprotobyname(pointer(name_address).cast()) };
            if !found.is_null() {
                let entry = unsafe { &*found };
                let protocol_name = unsafe { std::ffi::CStr::from_ptr(entry.p_name) }.to_bytes().to_vec();
                return Ret::U32(write_protoent(&protocol_name, entry.p_proto));
            }
            let queried = mem().string(name_address);
            if let Some(&(builtin_name, number)) = BUILTIN_PROTOCOLS
                .iter()
                .find(|&&(entry_name, _)| entry_name.eq_ignore_ascii_case(&queried))
            {
                return Ret::U32(write_protoent(builtin_name.as_bytes(), number));
            }
            Ret::U32(0)
        }),
        "getprotobynumber" => handler!(|uc, args| {
            let number = args.i32();
            let found = unsafe { libc::getprotobynumber(number) };
            if !found.is_null() {
                let entry = unsafe { &*found };
                let protocol_name = unsafe { std::ffi::CStr::from_ptr(entry.p_name) }.to_bytes().to_vec();
                return Ret::U32(write_protoent(&protocol_name, entry.p_proto));
            }
            if let Some(&(builtin_name, proto)) = BUILTIN_PROTOCOLS
                .iter()
                .find(|&&(_, entry_number)| entry_number == number)
            {
                return Ret::U32(write_protoent(builtin_name.as_bytes(), proto));
            }
            Ret::U32(0)
        }),
        "nsdispatch" => handler!(|uc, args| {
            let (return_value, dispatch_table, database, method, defaults) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let variadic_pointer = uc.reg(SP).wrapping_add(4);
            Ret::U32(run_nsdispatch(
                uc,
                return_value,
                dispatch_table,
                database,
                method,
                defaults,
                variadic_pointer,
            ))
        }),
        _ => super::network_tables_api28::handler(name),
    }
}

fn host_error_message(code: i32) -> &'static str {
    match code {
        NETDB_INTERNAL => "Resolver internal error",
        NETDB_SUCCESS => "Resolver Error 0 (no error)",
        HOST_NOT_FOUND => "Unknown host",
        TRY_AGAIN => "Host name lookup failure",
        NO_RECOVERY => "Unknown server error",
        NO_DATA => "No address associated with name",
        _ => "Unknown resolver error",
    }
}

fn set_h_errno(uc: &Uc, code: i32) {
    mem().write_u32(uc.get_data().errno_slot + runtime::H_ERRNO_OFFSET, code as u32);
}

pub(super) fn eai_to_h_errno(error: i32) -> i32 {
    match error {
        libc::EAI_AGAIN => TRY_AGAIN,
        libc::EAI_FAIL | libc::EAI_MEMORY | libc::EAI_SYSTEM => NO_RECOVERY,
        libc::EAI_NODATA | 0 => NO_DATA,
        _ => HOST_NOT_FOUND,
    }
}

pub(super) fn lookup_host_addresses(name_bytes: Vec<u8>, family: i32) -> (Vec<Vec<u8>>, i32) {
    let Ok(name_text) = std::ffi::CString::new(name_bytes) else {
        return (Vec::new(), libc::EAI_NONAME);
    };
    without_gil(move || {
        let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
        hints.ai_family = family;
        hints.ai_socktype = libc::SOCK_STREAM;
        let mut list: *mut libc::addrinfo = std::ptr::null_mut();
        let mut found: Vec<Vec<u8>> = Vec::new();
        let error = unsafe { libc::getaddrinfo(name_text.as_ptr(), std::ptr::null(), &hints, &mut list) };
        if error == 0 {
            let mut node = list;
            while !node.is_null() && found.len() < HOSTENT_MAX_ADDRESSES {
                let entry = unsafe { &*node };
                let bytes = if family == libc::AF_INET && !entry.ai_addr.is_null() {
                    let socket_address = unsafe { &*(entry.ai_addr as *const libc::sockaddr_in) };
                    Some(socket_address.sin_addr.s_addr.to_ne_bytes().to_vec())
                } else if family == libc::AF_INET6 && !entry.ai_addr.is_null() {
                    let socket_address = unsafe { &*(entry.ai_addr as *const libc::sockaddr_in6) };
                    Some(socket_address.sin6_addr.s6_addr.to_vec())
                } else {
                    None
                };
                if let Some(octets) = bytes {
                    if !found.contains(&octets) {
                        found.push(octets);
                    }
                }
                node = entry.ai_next;
            }
            unsafe { libc::freeaddrinfo(list) };
        }
        (found, error)
    })
}

fn handle_gethostbyname2(uc: &Uc, name_address: u32, family: i32) -> Ret {
    if name_address == 0 {
        set_h_errno(uc, HOST_NOT_FOUND);
        return Ret::U32(0);
    }
    let address_size = match family {
        libc::AF_INET => 4,
        libc::AF_INET6 => 16,
        _ => {
            mem().write_u32(uc.get_data().errno_slot, libc::EAFNOSUPPORT as u32);
            set_h_errno(uc, NETDB_INTERNAL);
            return Ret::U32(0);
        }
    };
    let name_bytes = mem().null_terminated(name_address).to_bytes().to_vec();
    let (addresses, error) = lookup_host_addresses(name_bytes.clone(), family);
    if addresses.is_empty() {
        set_h_errno(uc, eai_to_h_errno(error));
        return Ret::U32(0);
    }
    set_h_errno(uc, NETDB_SUCCESS);
    Ret::U32(write_hostent_family(&name_bytes, family, address_size, &addresses))
}

fn handle_gethostbyname_reentrant(
    name_address: u32,
    result_struct: u32,
    buffer: u32,
    buffer_length: u32,
    out_pointer: u32,
    h_errno_out: u32,
) -> Ret {
    if out_pointer != 0 {
        mem().write_u32(out_pointer, 0);
    }
    if name_address == 0 || result_struct == 0 || buffer == 0 {
        return Ret::U32(libc::EINVAL as u32);
    }
    let name_bytes = mem().null_terminated(name_address).to_bytes().to_vec();
    let (addresses, error) = lookup_host_addresses(name_bytes.clone(), libc::AF_INET);
    if addresses.is_empty() {
        if h_errno_out != 0 {
            mem().write_u32(h_errno_out, eai_to_h_errno(error) as u32);
        }
        return Ret::U32(0);
    }
    let start = (buffer + 3) & !3;
    let end = buffer.saturating_add(buffer_length);
    let aliases_address = start;
    let address_list = aliases_address + 4;
    let address_bytes = address_list + (addresses.len() as u32 + 1) * 4;
    let name_storage = address_bytes + addresses.len() as u32 * 4;
    let needed_end = name_storage + name_bytes.len() as u32 + 1;
    if needed_end > end {
        if h_errno_out != 0 {
            mem().write_u32(h_errno_out, NETDB_INTERNAL as u32);
        }
        return Ret::U32(libc::ERANGE as u32);
    }
    let memory = mem();
    memory.write_u32(aliases_address, 0);
    for (i, address) in addresses.iter().enumerate() {
        let slot = address_bytes + i as u32 * 4;
        memory.write_bytes(slot, address);
        memory.write_u32(address_list + i as u32 * 4, slot);
    }
    memory.write_u32(address_list + addresses.len() as u32 * 4, 0);
    memory.write_bytes(name_storage, &name_bytes);
    memory.write_u8(name_storage + name_bytes.len() as u32, 0);

    memory.write_u32(result_struct, name_storage);
    memory.write_u32(result_struct + 4, aliases_address);
    memory.write_u32(result_struct + 8, libc::AF_INET as u32);
    memory.write_u32(result_struct + 12, 4);
    memory.write_u32(result_struct + 16, address_list);
    if h_errno_out != 0 {
        mem().write_u32(h_errno_out, NETDB_SUCCESS as u32);
    }
    if out_pointer != 0 {
        memory.write_u32(out_pointer, result_struct);
    }
    Ret::U32(0)
}

fn handle_gethostbyaddr(uc: &Uc, address: u32, length: u32, family: i32) -> Ret {
    if address == 0 {
        set_h_errno(uc, HOST_NOT_FOUND);
        return Ret::U32(0);
    }
    let expected = match family {
        libc::AF_INET => 4u32,
        libc::AF_INET6 => 16u32,
        _ => {
            mem().write_u32(uc.get_data().errno_slot, libc::EAFNOSUPPORT as u32);
            set_h_errno(uc, NETDB_INTERNAL);
            return Ret::U32(0);
        }
    };
    if length != expected {
        mem().write_u32(uc.get_data().errno_slot, libc::EINVAL as u32);
        set_h_errno(uc, NETDB_INTERNAL);
        return Ret::U32(0);
    }
    let raw = mem().bytes(address, expected as usize).to_vec();
    let (status, resolved_name) = lookup_reverse_host_name(raw.clone(), family);
    if status != 0 || resolved_name.is_empty() {
        set_h_errno(uc, eai_to_h_errno(status));
        return Ret::U32(0);
    }
    set_h_errno(uc, NETDB_SUCCESS);
    Ret::U32(write_hostent_family(&resolved_name, family, expected as usize, &[raw]))
}

pub(super) fn lookup_reverse_host_name(raw_copy: Vec<u8>, family: i32) -> (i32, Vec<u8>) {
    without_gil(move || {
        let mut host_name = [0u8; 256];
        let code = if family == libc::AF_INET {
            let mut socket_address: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            socket_address.sin_family = libc::AF_INET as _;
            socket_address.sin_addr.s_addr = u32::from_ne_bytes(raw_copy.try_into().unwrap());
            unsafe {
                libc::getnameinfo(
                    (&socket_address as *const libc::sockaddr_in).cast(),
                    std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
                    host_name.as_mut_ptr().cast(),
                    host_name.len() as _,
                    std::ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        } else {
            let mut socket_address: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
            socket_address.sin6_family = libc::AF_INET6 as _;
            socket_address.sin6_addr.s6_addr = raw_copy.try_into().unwrap();
            unsafe {
                libc::getnameinfo(
                    (&socket_address as *const libc::sockaddr_in6).cast(),
                    std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t,
                    host_name.as_mut_ptr().cast(),
                    host_name.len() as _,
                    std::ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        };
        let end = host_name.iter().position(|&byte| byte == 0).unwrap_or(host_name.len());
        (code, host_name[..end].to_vec())
    })
}

fn copy_host_servent(found: *mut libc::servent) -> u32 {
    if found.is_null() {
        return 0;
    }
    let entry = unsafe { &*found };
    let name = if entry.s_name.is_null() {
        Vec::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(entry.s_name) }.to_bytes().to_vec()
    };
    let protocol = if entry.s_proto.is_null() {
        Vec::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(entry.s_proto) }.to_bytes().to_vec()
    };
    write_servent(&name, entry.s_port, &protocol)
}

pub(super) fn write_protoent(name: &[u8], protocol: i32) -> u32 {
    let base = {
        let mut runtime = shared();
        if runtime.state.protoent == 0 {
            let area = runtime.misc_alloc(PROTOENT_NAME + PROTOENT_NAME_SIZE, 4);
            runtime.state.protoent = area;
        }
        runtime.state.protoent
    };
    let memory = mem();
    let trimmed = &name[..name.len().min(PROTOENT_NAME_SIZE as usize - 1)];
    memory.write_bytes(base + PROTOENT_NAME, trimmed);
    memory.write_u8(base + PROTOENT_NAME + trimmed.len() as u32, 0);
    memory.write_u32(base + PROTOENT_ALIASES, 0);
    memory.write_u32(base, base + PROTOENT_NAME);
    memory.write_u32(base + 4, base + PROTOENT_ALIASES);
    memory.write_u32(base + 8, protocol as u32);
    base
}

fn run_nsdispatch(
    uc: &mut Uc,
    return_value: u32,
    dispatch_table: u32,
    database: u32,
    method: u32,
    defaults: u32,
    variadic_pointer: u32,
) -> u32 {
    if database == 0 || method == 0 || defaults == 0 {
        return NS_UNAVAIL;
    }
    let memory = mem();
    let mut table_entries = Vec::new();
    if dispatch_table != 0 {
        let mut table_offset = 0u32;
        loop {
            let entry_address = dispatch_table + table_offset * 12;
            let source_address = memory.read_u32(entry_address);
            if source_address == 0 {
                break;
            }
            let callback = memory.read_u32(entry_address + 4);
            let cookie = memory.read_u32(entry_address + 8);
            table_entries.push((memory.string(source_address), callback, cookie));
            table_offset += 1;
            if table_offset >= 64 {
                break;
            }
        }
    }
    let mut default_sources = Vec::new();
    let mut default_offset = 0u32;
    loop {
        let entry_address = defaults + default_offset * 8;
        let name_address = memory.read_u32(entry_address);
        if name_address == 0 {
            break;
        }
        let flags = memory.read_u32(entry_address + 4);
        default_sources.push((memory.string(name_address), flags));
        default_offset += 1;
        if default_offset >= 64 {
            break;
        }
    }
    if default_sources.is_empty() {
        return NS_NOTFOUND;
    }
    let force_all = (default_sources[0].1 & NS_FORCEALL) != 0;
    let mut result = 0u32;
    for (source_name, flags) in default_sources {
        let matched = table_entries
            .iter()
            .find(|(entry_name, _, _)| *entry_name == source_name)
            .map(|&(_, callback, cookie)| (callback, cookie));
        let Some((callback, cookie)) = matched else {
            result = 0;
            continue;
        };
        if callback == 0 {
            result = 0;
            continue;
        }
        let Ok(status) = call_guest(uc, callback, &[return_value, cookie, variadic_pointer]) else {
            break;
        };
        result = status as u32;
        if force_all {
            continue;
        }
        if (flags & result) != 0 {
            break;
        }
        if (result & NS_UNAVAIL) != 0 && mem().read_u32(uc.get_data().errno_slot) == GUEST_ENOSPC {
            break;
        }
    }
    let final_status = result & 0xFF;
    if final_status == 0 {
        NS_NOTFOUND
    } else {
        final_status
    }
}
