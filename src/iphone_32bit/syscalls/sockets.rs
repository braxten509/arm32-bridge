//! Socket BSD system calls for 32-bit Apple (armv7) programs.
//!
//! Used by `super::apple_syscall` alongside `super::files`, `super::bsd`, and `super::mach`.
//! Uses `crate::engine::runtime`, `super::{check_mapped, darwin_errno, last_darwin_errno,
//! SyscallOutcome}`, and host `libc`.
//!
//! Translates Darwin `sockaddr` (`{ sa_len, sa_family, ... }`) and `AF_INET6`/`SOL_SOCKET`
//! constants to Linux, copies buffers through owned storage while the GIL is released, and closes
//! accepted descriptors if guest address copy-out fails.
//!
//! Main parts, in order: Darwin socket constants, `dispatch_socket_syscall`, address translation
//! helpers, and per-syscall socket implementations.

use crate::engine::runtime::{self, mem};

use super::{check_mapped, darwin_errno, last_darwin_errno, SyscallOutcome};

const SYS_RECVFROM: u32 = 29;
const SYS_ACCEPT: u32 = 30;
const SYS_GETPEERNAME: u32 = 31;
const SYS_GETSOCKNAME: u32 = 32;
const SYS_SOCKET: u32 = 97;
const SYS_CONNECT: u32 = 98;
const SYS_BIND: u32 = 104;
const SYS_SETSOCKOPT: u32 = 105;
const SYS_LISTEN: u32 = 106;
const SYS_GETSOCKOPT: u32 = 118;
const SYS_SENDTO: u32 = 133;
const SYS_SHUTDOWN: u32 = 134;
const SYS_SOCKETPAIR: u32 = 135;
const SYS_RECVFROM_NOCANCEL: u32 = 403;
const SYS_ACCEPT_NOCANCEL: u32 = 404;
const SYS_CONNECT_NOCANCEL: u32 = 409;
const SYS_SENDTO_NOCANCEL: u32 = 413;

const DARWIN_EINVAL: u32 = 22;
const DARWIN_AF_INET6: i32 = 30;
const DARWIN_SOL_SOCKET: i32 = 0xffff;
const DARWIN_SO_REUSEADDR: i32 = 0x0004;
const DARWIN_SO_KEEPALIVE: i32 = 0x0008;
const DARWIN_SO_BROADCAST: i32 = 0x0020;
const DARWIN_SO_LINGER: i32 = 0x0080;
const DARWIN_SO_SNDBUF: i32 = 0x1001;
const DARWIN_SO_RCVBUF: i32 = 0x1002;
const DARWIN_SO_ERROR: i32 = 0x1007;
const DARWIN_SO_TYPE: i32 = 0x1008;
const DARWIN_SO_NOSIGPIPE: i32 = 0x1022;
const MAX_SOCKET_BUFFER_BYTES: usize = 64 * 1024 * 1024;

/// Handles a Darwin socket BSD syscall, returning `None` if `number` belongs to another group.
pub(super) fn dispatch_socket_syscall(number: u32, args: [u32; 7]) -> Option<SyscallOutcome> {
    let outcome = match number {
        SYS_SOCKET => syscall_socket(args[0] as i32, args[1] as i32, args[2] as i32),
        SYS_CONNECT | SYS_CONNECT_NOCANCEL => syscall_connect_or_bind(args[0] as i32, args[1], args[2], true),
        SYS_BIND => syscall_connect_or_bind(args[0] as i32, args[1], args[2], false),
        SYS_LISTEN => checked_i32(unsafe { libc::listen(args[0] as i32, args[1] as i32) }),
        SYS_ACCEPT | SYS_ACCEPT_NOCANCEL => syscall_accept(args[0] as i32, args[1], args[2]),
        SYS_GETSOCKNAME => syscall_sockname(args[0] as i32, args[1], args[2], false),
        SYS_GETPEERNAME => syscall_sockname(args[0] as i32, args[1], args[2], true),
        SYS_SENDTO | SYS_SENDTO_NOCANCEL => {
            syscall_sendto(args[0] as i32, args[1], args[2], args[3] as i32, args[4], args[5])
        }
        SYS_RECVFROM | SYS_RECVFROM_NOCANCEL => {
            syscall_recvfrom(args[0] as i32, args[1], args[2], args[3] as i32, args[4], args[5])
        }
        SYS_SHUTDOWN => checked_i32(unsafe { libc::shutdown(args[0] as i32, args[1] as i32) }),
        SYS_SOCKETPAIR => syscall_socketpair(args[0] as i32, args[1] as i32, args[2] as i32, args[3]),
        SYS_SETSOCKOPT => syscall_setsockopt(args[0] as i32, args[1] as i32, args[2] as i32, args[3], args[4]),
        SYS_GETSOCKOPT => syscall_getsockopt(args[0] as i32, args[1] as i32, args[2] as i32, args[3], args[4]),
        _ => return None,
    };
    Some(outcome)
}

fn checked_i32(result: i32) -> SyscallOutcome {
    if result < 0 {
        Err(last_darwin_errno())
    } else {
        Ok((result as u32, 0))
    }
}

fn darwin_family_to_linux(family: i32) -> i32 {
    if family == DARWIN_AF_INET6 {
        libc::AF_INET6
    } else {
        family
    }
}

fn linux_family_to_darwin(family: u16) -> u8 {
    if i32::from(family) == libc::AF_INET6 {
        DARWIN_AF_INET6 as u8
    } else {
        family as u8
    }
}

fn darwin_to_linux_sockaddr(address: u32, length: u32) -> Result<Vec<u8>, u32> {
    if length < 2 {
        return Err(DARWIN_EINVAL);
    }
    check_mapped(address, length)?;
    let mut bytes = mem().bytes(address, length as usize).to_vec();
    let darwin_family = bytes[1] as i32;
    let linux_family = darwin_family_to_linux(darwin_family) as u16;
    bytes[0..2].copy_from_slice(&linux_family.to_ne_bytes());
    Ok(bytes)
}

fn write_linux_to_darwin_sockaddr(
    address: u32,
    length_pointer: u32,
    raw: &[u8],
    actual_length: u32,
) -> Result<(), u32> {
    if address == 0 || length_pointer == 0 {
        return Ok(());
    }
    check_mapped(length_pointer, 4)?;
    let memory = mem();
    let capacity = memory.read_u32(length_pointer);
    let copy = capacity.min(actual_length) as usize;
    if copy >= 2 {
        check_mapped(address, copy as u32)?;
        let mut darwin = raw[..copy].to_vec();
        let linux_family = u16::from_ne_bytes([raw[0], raw[1]]);
        darwin[0] = actual_length.min(u8::MAX as u32) as u8;
        darwin[1] = linux_family_to_darwin(linux_family);
        memory.write_bytes(address, &darwin);
    }
    memory.write_u32(length_pointer, actual_length);
    Ok(())
}

fn syscall_socket(domain: i32, kind: i32, protocol: i32) -> SyscallOutcome {
    checked_i32(unsafe { libc::socket(darwin_family_to_linux(domain), kind, protocol) })
}

fn syscall_connect_or_bind(descriptor: i32, address: u32, length: u32, is_connect: bool) -> SyscallOutcome {
    let raw = darwin_to_linux_sockaddr(address, length)?;
    let (result, errno) = runtime::without_gil(|| {
        let value = if is_connect {
            unsafe { libc::connect(descriptor, raw.as_ptr().cast(), raw.len() as libc::socklen_t) }
        } else {
            unsafe { libc::bind(descriptor, raw.as_ptr().cast(), raw.len() as libc::socklen_t) }
        };
        (value, last_darwin_errno())
    });
    if result < 0 {
        Err(errno)
    } else {
        Ok((result as u32, 0))
    }
}

fn syscall_accept(descriptor: i32, address: u32, length_pointer: u32) -> SyscallOutcome {
    let mut storage = [0u8; 128];
    let mut host_length = storage.len() as libc::socklen_t;
    let (result, errno) = runtime::without_gil(|| {
        let value = unsafe { libc::accept(descriptor, storage.as_mut_ptr().cast(), &mut host_length) };
        (value, last_darwin_errno())
    });
    if result < 0 {
        return Err(errno);
    }
    if let Err(copy_error) = write_linux_to_darwin_sockaddr(address, length_pointer, &storage, host_length) {
        unsafe { libc::close(result) };
        return Err(copy_error);
    }
    Ok((result as u32, 0))
}

fn syscall_sockname(descriptor: i32, address: u32, length_pointer: u32, is_peer: bool) -> SyscallOutcome {
    let mut storage = [0u8; 128];
    let mut host_length = storage.len() as libc::socklen_t;
    let result = if is_peer {
        unsafe { libc::getpeername(descriptor, storage.as_mut_ptr().cast(), &mut host_length) }
    } else {
        unsafe { libc::getsockname(descriptor, storage.as_mut_ptr().cast(), &mut host_length) }
    };
    if result < 0 {
        return Err(last_darwin_errno());
    }
    write_linux_to_darwin_sockaddr(address, length_pointer, &storage, host_length)?;
    Ok((0, 0))
}

fn syscall_sendto(
    descriptor: i32,
    buffer: u32,
    length: u32,
    flags: i32,
    to_address: u32,
    to_length: u32,
) -> SyscallOutcome {
    let clamped = (length as usize).min(MAX_SOCKET_BUFFER_BYTES);
    check_mapped(buffer, clamped as u32)?;
    let destination = if to_address != 0 {
        Some(darwin_to_linux_sockaddr(to_address, to_length)?)
    } else {
        None
    };
    let payload = if clamped == 0 {
        Vec::new()
    } else {
        mem().bytes(buffer, clamped).to_vec()
    };
    let host_flags = flags | libc::MSG_NOSIGNAL;
    let (result, errno) = runtime::without_gil(|| {
        let (destination_pointer, destination_length) = destination
            .as_ref()
            .map_or((std::ptr::null(), 0), |raw| (raw.as_ptr().cast(), raw.len() as u32));
        let sent = unsafe {
            libc::sendto(
                descriptor,
                payload.as_ptr().cast(),
                payload.len(),
                host_flags,
                destination_pointer,
                destination_length,
            )
        };
        (sent, last_darwin_errno())
    });
    if result < 0 {
        Err(errno)
    } else {
        Ok((result as u32, 0))
    }
}

fn syscall_recvfrom(
    descriptor: i32,
    buffer: u32,
    length: u32,
    flags: i32,
    from_address: u32,
    from_length_pointer: u32,
) -> SyscallOutcome {
    let clamped = (length as usize).min(MAX_SOCKET_BUFFER_BYTES);
    check_mapped(buffer, clamped as u32)?;
    let mut storage = [0u8; 128];
    let mut host_length = storage.len() as libc::socklen_t;
    let mut owned = vec![0u8; clamped];
    let (result, errno) = runtime::without_gil(|| {
        let received = unsafe {
            libc::recvfrom(
                descriptor,
                owned.as_mut_ptr().cast(),
                owned.len(),
                flags,
                if from_address != 0 {
                    storage.as_mut_ptr().cast()
                } else {
                    std::ptr::null_mut()
                },
                if from_address != 0 {
                    &mut host_length
                } else {
                    std::ptr::null_mut()
                },
            )
        };
        (received, last_darwin_errno())
    });
    if result < 0 {
        return Err(errno);
    }
    let received = result as usize;
    if received > 0 {
        check_mapped(buffer, received as u32)?;
        mem().write_bytes(buffer, &owned[..received]);
    }
    write_linux_to_darwin_sockaddr(from_address, from_length_pointer, &storage, host_length)?;
    Ok((result as u32, 0))
}

fn syscall_socketpair(domain: i32, kind: i32, protocol: i32, vector_address: u32) -> SyscallOutcome {
    check_mapped(vector_address, 8)?;
    let mut pair = [0i32; 2];
    if unsafe { libc::socketpair(darwin_family_to_linux(domain), kind, protocol, pair.as_mut_ptr()) } < 0 {
        return Err(last_darwin_errno());
    }
    let memory = mem();
    memory.write_u32(vector_address, pair[0] as u32);
    memory.write_u32(vector_address + 4, pair[1] as u32);
    Ok((0, 0))
}

fn map_sockopt(level: i32, name: i32) -> Option<(i32, i32)> {
    if level == DARWIN_SOL_SOCKET {
        let host_name = match name {
            DARWIN_SO_REUSEADDR => libc::SO_REUSEADDR,
            DARWIN_SO_KEEPALIVE => libc::SO_KEEPALIVE,
            DARWIN_SO_BROADCAST => libc::SO_BROADCAST,
            DARWIN_SO_LINGER => libc::SO_LINGER,
            DARWIN_SO_SNDBUF => libc::SO_SNDBUF,
            DARWIN_SO_RCVBUF => libc::SO_RCVBUF,
            DARWIN_SO_ERROR => libc::SO_ERROR,
            DARWIN_SO_TYPE => libc::SO_TYPE,
            _ => return None,
        };
        return Some((libc::SOL_SOCKET, host_name));
    }
    Some((level, name))
}

fn syscall_setsockopt(descriptor: i32, level: i32, name: i32, value: u32, length: u32) -> SyscallOutcome {
    if level == DARWIN_SOL_SOCKET && name == DARWIN_SO_NOSIGPIPE {
        return Ok((0, 0));
    }
    check_mapped(value, length)?;
    let Some((host_level, host_name)) = map_sockopt(level, name) else {
        return Err(DARWIN_EINVAL);
    };
    checked_i32(unsafe { libc::setsockopt(descriptor, host_level, host_name, mem().host(value).cast(), length) })
}

fn syscall_getsockopt(descriptor: i32, level: i32, name: i32, value: u32, length_pointer: u32) -> SyscallOutcome {
    check_mapped(length_pointer, 4)?;
    let memory = mem();
    let mut host_length = memory.read_u32(length_pointer);
    check_mapped(value, host_length)?;
    let Some((host_level, host_name)) = map_sockopt(level, name) else {
        return Err(DARWIN_EINVAL);
    };
    let result = unsafe {
        libc::getsockopt(
            descriptor,
            host_level,
            host_name,
            memory.host(value).cast(),
            &mut host_length,
        )
    };
    if result < 0 {
        return Err(last_darwin_errno());
    }
    if level == DARWIN_SOL_SOCKET && name == DARWIN_SO_ERROR && host_length >= 4 {
        let linux_error = memory.read_u32(value) as i32;
        if linux_error != 0 {
            memory.write_u32(value, darwin_errno(linux_error) as u32);
        }
    }
    memory.write_u32(length_pointer, host_length);
    Ok((0, 0))
}
