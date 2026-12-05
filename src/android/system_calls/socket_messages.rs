//! Extended socket message, reserved-port, and interface-list system calls.
//!
//! Used by `super::sockets::handler` to handle `__socket`, `__connect`, `sendmsg`/`recvmsg`,
//! `sendmmsg`/`recvmmsg`, `__cmsg_nxthdr`, `bindresvport`, and `SIOCGIFCONF`. Uses
//! `super::socket_control` for 32-bit `msghdr`/`cmsghdr` marshaling, `super::sockets` blocking
//! helpers, and `crate::engine::runtime`.
//!
//! Main parts, in order: ABI types and constants, `interface_list`, `handler` dispatch,
//! single/batch message handlers, and `bindresvport`.

use super::socket_control::{
    guest_range_mapped, next_control_header, prepare_guest_msghdr, write_received_msghdr, PreparedMessage,
    GUEST_MMSGHDR_SIZE, GUEST_MSGHDR_SIZE, MAX_BATCH_CONTROL_BYTES, MAX_IOV_COUNT,
};
use super::sockets::{blocking, finish, host_call, pointer, send_to};
use crate::engine::log;
use crate::engine::runtime::{mem, stop_with_fault, ArgSource, Handler, Ret, Uc};
use crate::handler;

const RESERVED_PORT_START: u16 = 600;
const RESERVED_PORT_END: u16 = 1024;
const SIOCGIFCONF: u32 = 0x8912;
const IFREQ_SIZE: usize = 32;
const HOST_IFREQ_SIZE: usize = 40;
const GUEST_TIMESPEC_SIZE: u32 = 8;

#[repr(C)]
struct HostIfconf {
    length: i32,
    buffer: *mut u8,
}

#[repr(C)]
struct HostMmsghdr {
    msg_hdr: libc::msghdr,
    msg_len: libc::c_uint,
}

/// SIOCGIFCONF: returns network interfaces as 32-byte guest `ifreq` entries (host is 40 bytes).
pub(super) fn interface_list(uc: &Uc, fd: i32, argument: u32) -> Ret {
    let guest_length = mem().read_u32(argument) as i32;
    let guest_buffer = mem().read_u32(argument + 4);
    let mut host = vec![0u8; guest_length.max(0) as usize / IFREQ_SIZE * HOST_IFREQ_SIZE];
    let buffer = if guest_buffer == 0 {
        std::ptr::null_mut()
    } else {
        host.as_mut_ptr()
    };
    let mut config = HostIfconf {
        length: host.len() as i32,
        buffer,
    };
    let result = unsafe { libc::ioctl(fd, SIOCGIFCONF as _, &mut config) };
    if result < 0 {
        return finish(uc, -1, std::io::Error::last_os_error().raw_os_error().unwrap_or(0));
    }
    let count = config.length.max(0) as usize / HOST_IFREQ_SIZE;
    if guest_buffer != 0 {
        for i in 0..count {
            let entry = &host[i * HOST_IFREQ_SIZE..i * HOST_IFREQ_SIZE + IFREQ_SIZE];
            mem().write_bytes(guest_buffer + (i * IFREQ_SIZE) as u32, entry);
        }
    }
    mem().write_u32(argument, (count * IFREQ_SIZE) as u32);
    Ret::U32(0)
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__socket" => handler!(|uc, args| {
            let (domain, kind, protocol) = (args.i32(), args.i32(), args.i32());
            host_call(uc, || unsafe { libc::socket(domain, kind, protocol) } as i64)
        }),
        "__connect" => handler!(|uc, args| {
            let (fd, address, length) = (args.i32(), args.u32(), args.u32());
            let address = pointer(address) as usize;
            blocking(
                uc,
                move || unsafe { libc::connect(fd, address as *const libc::sockaddr, length) } as i64,
            )
        }),
        "__cmsg_nxthdr" => handler!(|uc, args| {
            let (header_address, control_address) = (args.u32(), args.u32());
            Ret::U32(next_control_header(header_address, control_address))
        }),
        "sendmsg" => handler!(|uc, args| {
            let (fd, header_address, flags) = (args.i32(), args.u32(), args.i32());
            handle_sendmsg(uc, fd, header_address, flags)
        }),
        "recvmsg" => handler!(|uc, args| {
            let (fd, header_address, flags) = (args.i32(), args.u32(), args.i32());
            handle_recvmsg(uc, fd, header_address, flags)
        }),
        "sendmmsg" => handler!(|uc, args| {
            let (fd, messages_address, count, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            handle_sendmmsg(uc, fd, messages_address, count, flags)
        }),
        "recvmmsg" => handler!(|uc, args| {
            let (fd, messages_address, count, flags, timeout_address) =
                (args.i32(), args.u32(), args.u32(), args.i32(), args.u32());
            handle_recvmmsg(uc, fd, messages_address, count, flags, timeout_address)
        }),
        "bindresvport" => handler!(|uc, args| {
            let (fd, address) = (args.i32(), args.u32());
            handle_bindresvport(uc, fd, address)
        }),
        "__sendto_chk" => handler!(|uc, args| {
            let (fd, buffer, length, buffer_size, flags, address, address_length) = (
                args.i32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.i32(),
                args.u32(),
                args.u32(),
            );
            if length > i32::MAX as u32 {
                let message = format!("FORTIFY: sendto: length exceeds SSIZE_MAX ({length})");
                log::line(&format!("[bridge] {message}"));
                stop_with_fault(uc, message);
                return Ret::U32(u32::MAX);
            }
            if buffer_size != u32::MAX && length > buffer_size {
                let message = format!("FORTIFY: sendto: buffer overflow ({length} > {buffer_size})");
                log::line(&format!("[bridge] {message}"));
                stop_with_fault(uc, message);
                return Ret::U32(u32::MAX);
            }
            send_to(uc, fd, buffer, length, flags, address, address_length)
        }),
        _ => None,
    }
}

fn handle_sendmsg(uc: &Uc, fd: i32, header_address: u32, flags: i32) -> Ret {
    let mut budget = MAX_BATCH_CONTROL_BYTES;
    let mut prepared = match prepare_guest_msghdr(header_address, false, &mut budget) {
        Ok(value) => value,
        Err(error) => return finish(uc, -1, error),
    };
    let host_header = prepared.as_msghdr();
    let header_pointer = (&host_header as *const libc::msghdr) as usize;
    blocking(
        uc,
        move || unsafe { libc::sendmsg(fd, header_pointer as *const libc::msghdr, flags) } as i64,
    )
}

fn handle_recvmsg(uc: &Uc, fd: i32, header_address: u32, flags: i32) -> Ret {
    let mut budget = MAX_BATCH_CONTROL_BYTES;
    let mut prepared = match prepare_guest_msghdr(header_address, true, &mut budget) {
        Ok(value) => value,
        Err(error) => return finish(uc, -1, error),
    };
    let mut host_header = prepared.as_msghdr();
    let header_pointer = (&mut host_header as *mut libc::msghdr) as usize;
    let result = blocking(
        uc,
        move || unsafe { libc::recvmsg(fd, header_pointer as *mut libc::msghdr, flags) } as i64,
    );
    if !matches!(result, Ret::U32(u32::MAX)) {
        write_received_msghdr(header_address, &prepared, &host_header);
    }
    result
}

fn handle_sendmmsg(uc: &Uc, fd: i32, messages_address: u32, count: u32, flags: i32) -> Ret {
    if count == 0 {
        return Ret::U32(0);
    }
    let limited = count.min(MAX_IOV_COUNT);
    if messages_address == 0 || !guest_range_mapped(messages_address, limited * GUEST_MMSGHDR_SIZE) {
        return finish(uc, -1, libc::EFAULT);
    }
    let mut budget = MAX_BATCH_CONTROL_BYTES;
    let mut prepared: Vec<PreparedMessage> = Vec::with_capacity(limited as usize);
    for i in 0..limited {
        match prepare_guest_msghdr(messages_address + i * GUEST_MMSGHDR_SIZE, false, &mut budget) {
            Ok(item) => prepared.push(item),
            Err(error) => return finish(uc, -1, error),
        }
    }
    let mut host_messages: Vec<HostMmsghdr> = prepared
        .iter_mut()
        .map(|item| HostMmsghdr {
            msg_hdr: item.as_msghdr(),
            msg_len: 0,
        })
        .collect();
    let list_pointer = host_messages.as_mut_ptr() as usize;
    let result = blocking(uc, move || unsafe {
        libc::syscall(libc::SYS_sendmmsg, fd, list_pointer, limited as usize, flags) as i64
    });
    if let Ret::U32(sent) = result {
        if sent != u32::MAX {
            let memory = mem();
            for (i, entry) in host_messages.iter().enumerate().take(sent as usize) {
                memory.write_u32(
                    messages_address + i as u32 * GUEST_MMSGHDR_SIZE + GUEST_MSGHDR_SIZE,
                    entry.msg_len,
                );
            }
        }
    }
    result
}

fn handle_recvmmsg(uc: &Uc, fd: i32, messages_address: u32, count: u32, flags: i32, timeout_address: u32) -> Ret {
    if count == 0 {
        return Ret::U32(0);
    }
    let limited = count.min(MAX_IOV_COUNT);
    if messages_address == 0 || !guest_range_mapped(messages_address, limited * GUEST_MMSGHDR_SIZE) {
        return finish(uc, -1, libc::EFAULT);
    }
    let mut host_timeout = if timeout_address != 0 {
        if !guest_range_mapped(timeout_address, GUEST_TIMESPEC_SIZE) {
            return finish(uc, -1, libc::EFAULT);
        }
        let seconds = mem().read_u32(timeout_address) as i32;
        let nanoseconds = mem().read_u32(timeout_address + 4) as i32;
        if seconds < 0 || !(0..1_000_000_000).contains(&nanoseconds) {
            return finish(uc, -1, libc::EINVAL);
        }
        Some(libc::timespec {
            tv_sec: seconds as libc::time_t,
            tv_nsec: nanoseconds as libc::c_long,
        })
    } else {
        None
    };
    let mut budget = MAX_BATCH_CONTROL_BYTES;
    let mut prepared: Vec<PreparedMessage> = Vec::with_capacity(limited as usize);
    for i in 0..limited {
        match prepare_guest_msghdr(messages_address + i * GUEST_MMSGHDR_SIZE, true, &mut budget) {
            Ok(item) => prepared.push(item),
            Err(error) => return finish(uc, -1, error),
        }
    }
    let mut host_messages: Vec<HostMmsghdr> = prepared
        .iter_mut()
        .map(|item| HostMmsghdr {
            msg_hdr: item.as_msghdr(),
            msg_len: 0,
        })
        .collect();
    let list_pointer = host_messages.as_mut_ptr() as usize;
    let timeout_pointer = host_timeout
        .as_mut()
        .map_or(0usize, |value| std::ptr::from_mut(value) as usize);
    let result = blocking(uc, move || unsafe {
        libc::syscall(
            libc::SYS_recvmmsg,
            fd,
            list_pointer,
            limited as usize,
            flags,
            timeout_pointer,
        ) as i64
    });
    if let Ret::U32(received_count) = result {
        if received_count != u32::MAX {
            let memory = mem();
            for (i, entry) in host_messages.iter().enumerate().take(received_count as usize) {
                let guest_entry = messages_address + i as u32 * GUEST_MMSGHDR_SIZE;
                write_received_msghdr(guest_entry, &prepared[i], &entry.msg_hdr);
                memory.write_u32(guest_entry + GUEST_MSGHDR_SIZE, entry.msg_len);
            }
        }
    }
    if let Some(remaining) = host_timeout {
        mem().write_u32(timeout_address, remaining.tv_sec as i32 as u32);
        mem().write_u32(timeout_address + 4, remaining.tv_nsec as i32 as u32);
    }
    result
}

fn handle_bindresvport(uc: &Uc, fd: i32, address: u32) -> Ret {
    let mut socket_address: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    if address != 0 {
        let sockaddr_size = std::mem::size_of::<libc::sockaddr_in>() as u32;
        if !guest_range_mapped(address, sockaddr_size) {
            return finish(uc, -1, libc::EFAULT);
        }
        let memory = mem();
        let bytes = memory.bytes(address, sockaddr_size as usize);
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                (&mut socket_address as *mut libc::sockaddr_in).cast::<u8>(),
                bytes.len(),
            );
        }
        if socket_address.sin_family == 0 {
            socket_address.sin_family = libc::AF_INET as libc::sa_family_t;
        } else if socket_address.sin_family != libc::AF_INET as libc::sa_family_t {
            return finish(uc, -1, libc::EAFNOSUPPORT);
        }
    } else {
        socket_address.sin_family = libc::AF_INET as libc::sa_family_t;
    }
    let size = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    if socket_address.sin_port != 0 {
        return host_call(uc, || unsafe {
            libc::bind(fd, (&socket_address as *const libc::sockaddr_in).cast(), size) as i64
        });
    }
    let span = RESERVED_PORT_END - RESERVED_PORT_START;
    let start = RESERVED_PORT_START + (std::process::id() as u16 % span);
    for offset in 0..span {
        let port = RESERVED_PORT_START + ((start - RESERVED_PORT_START + offset) % span);
        socket_address.sin_port = port.to_be();
        let status = unsafe { libc::bind(fd, (&socket_address as *const libc::sockaddr_in).cast(), size) };
        if status == 0 {
            if address != 0 {
                mem().write_u16(address + 2, socket_address.sin_port);
            }
            return Ret::U32(0);
        }
        let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        if error != libc::EADDRINUSE {
            return finish(uc, -1, error);
        }
    }
    finish(uc, -1, libc::EADDRINUSE)
}
