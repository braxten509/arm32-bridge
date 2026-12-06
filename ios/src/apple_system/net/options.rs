//! Apple socket option translation (`setsockopt` and `getsockopt`).
//!
//! Used by `super::register`, `super::net_tests`, and `crate::iphone_32bit::net`. Uses
//! `super::addresses::set_errno`, `crate::apple_system::io::apple_errno` for `SO_ERROR`, and
//! `crate::loader::symbols` for registration.
//!
//! Main parts, in order: option level and layout constants, `OptionValue` conversion tags,
//! `register`, crate-internal `ios_setsockopt`/`ios_getsockopt`, and private option lookup.

use super::addresses::set_errno;
use crate::apple_system::io::apple_errno;
use crate::loader::symbols::Registry;

pub(super) const APPLE_SOL_SOCKET: i32 = 0xFFFF;

const LINGER_TICKS_PER_SECOND: i64 = 100;
const LINGER_TICKS_ROUNDING: i64 = 99;
const LINGER_BYTES: u32 = 8;
const APPLE_TIMEVAL_MIN_BYTES: u32 = 12;
const APPLE_TIMEVAL_BYTES: usize = 16;
const INT_OPTION_BYTES: u32 = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
enum OptionValue {
    /// Identical byte representation on Apple and Linux/Android.
    Same,
    /// A `timeval` span whose microseconds field is 32 bits on Apple.
    Time,
    /// Pending socket error translated into Apple's errno numbering (`SO_ERROR`).
    Error,
    /// Apple's `SO_LINGER` stores ticks (`1/100 s`), while the host stores whole seconds.
    LingerTicks,
    /// Apple's `SO_NOSIGPIPE` switch, always reported enabled here.
    NoSigpipe,
    /// Bytes waiting to be read (`SO_NREAD`).
    Waiting,
}

/// Registers `setsockopt` and `getsockopt`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("setsockopt", ios_setsockopt as usize);
    registry.function("getsockopt", ios_getsockopt as usize);
}

pub(crate) extern "C" fn ios_setsockopt(descriptor: i32, level: i32, name: i32, value: *const u8, length: u32) -> i32 {
    if level == libc::IPPROTO_TCP && gamebridge_offline::socket_http::is_offline_socket(descriptor) {
        return 0;
    }
    let Some((host_level, host_name, kind)) = host_option(level, name) else {
        crate::log!("setsockopt level {level:#x} option {name:#x}: not translated, refusing");
        set_errno(libc::ENOPROTOOPT);
        return -1;
    };
    // SO_NOSIGPIPE is answered without a system call, but Darwin still checks for EBADF first.
    if kind == OptionValue::NoSigpipe && unsafe { libc::fcntl(descriptor, libc::F_GETFD) } < 0 {
        return -1;
    }
    unsafe {
        match kind {
            OptionValue::NoSigpipe | OptionValue::Waiting => 0,
            OptionValue::LingerTicks => {
                if value.is_null() || length < LINGER_BYTES {
                    set_errno(libc::EINVAL);
                    return -1;
                }
                let ticks = i64::from((value.add(4) as *const i32).read_unaligned().max(0));
                let linger = libc::linger {
                    l_onoff: (value as *const i32).read_unaligned(),
                    l_linger: ((ticks + LINGER_TICKS_ROUNDING) / LINGER_TICKS_PER_SECOND) as i32,
                };
                libc::setsockopt(
                    descriptor,
                    host_level,
                    host_name,
                    &linger as *const _ as *const _,
                    LINGER_BYTES,
                )
            }
            OptionValue::Time => {
                if value.is_null() || length < APPLE_TIMEVAL_MIN_BYTES {
                    set_errno(libc::EINVAL);
                    return -1;
                }
                let time = libc::timeval {
                    tv_sec: (value as *const i64).read_unaligned(),
                    tv_usec: (value.add(8) as *const i32).read_unaligned() as _,
                };
                libc::setsockopt(
                    descriptor,
                    host_level,
                    host_name,
                    &time as *const _ as *const _,
                    std::mem::size_of::<libc::timeval>() as u32,
                )
            }
            _ => libc::setsockopt(descriptor, host_level, host_name, value as *const _, length),
        }
    }
}

pub(crate) extern "C" fn ios_getsockopt(
    descriptor: i32,
    level: i32,
    name: i32,
    value: *mut u8,
    length: *mut u32,
) -> i32 {
    let Some((host_level, host_name, kind)) = host_option(level, name) else {
        crate::log!("getsockopt level {level:#x} option {name:#x}: not translated, refusing");
        set_errno(libc::ENOPROTOOPT);
        return -1;
    };
    // SO_NOSIGPIPE is answered without a system call, but Darwin still checks for EBADF first.
    if kind == OptionValue::NoSigpipe && unsafe { libc::fcntl(descriptor, libc::F_GETFD) } < 0 {
        return -1;
    }
    unsafe {
        let write_integer = |number: i32| {
            if value.is_null() || length.is_null() || *length < INT_OPTION_BYTES {
                set_errno(libc::EINVAL);
                return -1;
            }
            (value as *mut i32).write_unaligned(number);
            *length = INT_OPTION_BYTES;
            0
        };
        match kind {
            OptionValue::NoSigpipe => write_integer(1),
            OptionValue::Waiting => {
                let mut waiting = 0i32;
                if libc::ioctl(descriptor, libc::FIONREAD as _, &mut waiting) != 0 {
                    return -1;
                }
                write_integer(waiting)
            }
            OptionValue::Error => {
                if let Some(error) = gamebridge_offline::socket_http::take_offline_socket_error(descriptor) {
                    return write_integer(apple_errno(error));
                }
                let mut error = 0i32;
                let mut size = INT_OPTION_BYTES;
                if libc::getsockopt(
                    descriptor,
                    host_level,
                    host_name,
                    &mut error as *mut _ as *mut _,
                    &mut size,
                ) != 0
                {
                    return -1;
                }
                write_integer(apple_errno(error))
            }
            OptionValue::Time => {
                let mut time: libc::timeval = std::mem::zeroed();
                let mut size = std::mem::size_of::<libc::timeval>() as u32;
                if libc::getsockopt(
                    descriptor,
                    host_level,
                    host_name,
                    &mut time as *mut _ as *mut _,
                    &mut size,
                ) != 0
                {
                    return -1;
                }
                if value.is_null() || length.is_null() || *length < APPLE_TIMEVAL_BYTES as u32 {
                    set_errno(libc::EINVAL);
                    return -1;
                }
                std::ptr::write_bytes(value, 0, APPLE_TIMEVAL_BYTES);
                (value as *mut i64).write_unaligned(time.tv_sec as i64);
                (value.add(8) as *mut i32).write_unaligned(time.tv_usec as i32);
                *length = APPLE_TIMEVAL_BYTES as u32;
                0
            }
            OptionValue::LingerTicks => {
                let mut linger = libc::linger {
                    l_onoff: 0,
                    l_linger: 0,
                };
                let mut size = LINGER_BYTES;
                if libc::getsockopt(
                    descriptor,
                    host_level,
                    host_name,
                    &mut linger as *mut _ as *mut _,
                    &mut size,
                ) != 0
                {
                    return -1;
                }
                if value.is_null() || length.is_null() || *length < LINGER_BYTES {
                    set_errno(libc::EINVAL);
                    return -1;
                }
                (value as *mut i32).write_unaligned(linger.l_onoff);
                (value.add(4) as *mut i32)
                    .write_unaligned(linger.l_linger.saturating_mul(LINGER_TICKS_PER_SECOND as i32));
                *length = LINGER_BYTES;
                0
            }
            OptionValue::Same => libc::getsockopt(descriptor, host_level, host_name, value as *mut _, length),
        }
    }
}

/// Maps an Apple `(level, option)` pair to the host `(level, option)` and value conversion rule.
fn host_option(level: i32, name: i32) -> Option<(i32, i32, OptionValue)> {
    use OptionValue::*;
    let (host_name, value) = match level {
        APPLE_SOL_SOCKET => {
            let found = match name {
                0x1 => (libc::SO_DEBUG, Same),
                0x2 => (libc::SO_ACCEPTCONN, Same),
                0x4 => (libc::SO_REUSEADDR, Same),
                0x8 => (libc::SO_KEEPALIVE, Same),
                0x10 => (libc::SO_DONTROUTE, Same),
                0x20 => (libc::SO_BROADCAST, Same),
                0x80 => (libc::SO_LINGER, LingerTicks),
                0x1080 => (libc::SO_LINGER, Same),
                0x100 => (libc::SO_OOBINLINE, Same),
                0x200 => (libc::SO_REUSEPORT, Same),
                0x1001 => (libc::SO_SNDBUF, Same),
                0x1002 => (libc::SO_RCVBUF, Same),
                0x1003 => (libc::SO_SNDLOWAT, Same),
                0x1004 => (libc::SO_RCVLOWAT, Same),
                0x1005 => (libc::SO_SNDTIMEO, Time),
                0x1006 => (libc::SO_RCVTIMEO, Time),
                0x1007 => (libc::SO_ERROR, Error),
                0x1008 => (libc::SO_TYPE, Same),
                0x1020 => (0, Waiting),
                0x1022 => (0, NoSigpipe),
                _ => return None,
            };
            return Some((libc::SOL_SOCKET, found.0, found.1));
        }
        libc::IPPROTO_TCP => match name {
            0x1 => (libc::TCP_NODELAY, Same),
            0x2 => (libc::TCP_MAXSEG, Same),
            0x10 => (libc::TCP_KEEPIDLE, Same),
            0x101 => (libc::TCP_KEEPINTVL, Same),
            0x102 => (libc::TCP_KEEPCNT, Same),
            _ => return None,
        },
        libc::IPPROTO_IP => match name {
            2 => (libc::IP_HDRINCL, Same),
            3 => (libc::IP_TOS, Same),
            4 => (libc::IP_TTL, Same),
            9 => (libc::IP_MULTICAST_IF, Same),
            10 => (libc::IP_MULTICAST_TTL, Same),
            11 => (libc::IP_MULTICAST_LOOP, Same),
            12 => (libc::IP_ADD_MEMBERSHIP, Same),
            13 => (libc::IP_DROP_MEMBERSHIP, Same),
            _ => return None,
        },
        libc::IPPROTO_IPV6 => match name {
            4 => (libc::IPV6_UNICAST_HOPS, Same),
            9 => (libc::IPV6_MULTICAST_IF, Same),
            10 => (libc::IPV6_MULTICAST_HOPS, Same),
            11 => (libc::IPV6_MULTICAST_LOOP, Same),
            12 => (libc::IPV6_ADD_MEMBERSHIP, Same),
            13 => (libc::IPV6_DROP_MEMBERSHIP, Same),
            27 => (libc::IPV6_V6ONLY, Same),
            _ => return None,
        },
        _ => return None,
    };
    Some((level, host_name, value))
}
