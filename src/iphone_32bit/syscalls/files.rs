//! File-descriptor and filesystem BSD system calls for 32-bit Apple (armv7) programs.
//!
//! Used by `super::apple_syscall` for direct `svc #0x80` file operations, delegating file/FS
//! status and polling calls to `super::metadata`. Uses `crate::engine::runtime`, host `libc`,
//! and `super::{check_mapped, last_darwin_errno, read_cstring, SyscallOutcome}`.
//!
//! Main parts, in order: Darwin syscall and flag constants, `dispatch_file_syscall`, Darwin
//! open/status flag translation, and private I/O and control helpers.

use std::ffi::CString;

use crate::engine::runtime::{self, mem};

use super::{check_mapped, last_darwin_errno, metadata, read_cstring, SyscallOutcome};

const SYS_READ: u32 = 3;
const SYS_WRITE: u32 = 4;
const SYS_OPEN: u32 = 5;
const SYS_CLOSE: u32 = 6;
const SYS_LINK: u32 = 9;
const SYS_UNLINK: u32 = 10;
const SYS_CHDIR: u32 = 12;
const SYS_FCHDIR: u32 = 13;
const SYS_CHMOD: u32 = 15;
const SYS_ACCESS: u32 = 33;
const SYS_SYNC: u32 = 36;
const SYS_DUP: u32 = 41;
const SYS_PIPE: u32 = 42;
const SYS_IOCTL: u32 = 54;
const SYS_SYMLINK: u32 = 57;
const SYS_READLINK: u32 = 58;
const SYS_UMASK: u32 = 60;
const SYS_DUP2: u32 = 90;
const SYS_FCNTL: u32 = 92;
const SYS_SELECT: u32 = 93;
const SYS_FSYNC: u32 = 95;
const SYS_READV: u32 = 120;
const SYS_WRITEV: u32 = 121;
const SYS_FCHMOD: u32 = 124;
const SYS_RENAME: u32 = 128;
const SYS_FLOCK: u32 = 131;
const SYS_MKDIR: u32 = 136;
const SYS_RMDIR: u32 = 137;
const SYS_UTIMES: u32 = 138;
const SYS_FUTIMES: u32 = 139;
const SYS_PREAD: u32 = 153;
const SYS_PWRITE: u32 = 154;
const SYS_FDATASYNC: u32 = 187;
const SYS_STAT: u32 = 188;
const SYS_FSTAT: u32 = 189;
const SYS_LSTAT: u32 = 190;
const SYS_LSEEK: u32 = 199;
const SYS_TRUNCATE: u32 = 200;
const SYS_FTRUNCATE: u32 = 201;
const SYS_POLL: u32 = 230;
const SYS_STAT64: u32 = 338;
const SYS_FSTAT64: u32 = 339;
const SYS_LSTAT64: u32 = 340;
const SYS_STATFS64: u32 = 345;
const SYS_FSTATFS64: u32 = 346;
const SYS_READ_NOCANCEL: u32 = 396;
const SYS_WRITE_NOCANCEL: u32 = 397;
const SYS_OPEN_NOCANCEL: u32 = 398;
const SYS_CLOSE_NOCANCEL: u32 = 399;
const SYS_FCNTL_NOCANCEL: u32 = 406;
const SYS_SELECT_NOCANCEL: u32 = 407;
const SYS_FSYNC_NOCANCEL: u32 = 408;
const SYS_READV_NOCANCEL: u32 = 411;
const SYS_WRITEV_NOCANCEL: u32 = 412;
const SYS_PREAD_NOCANCEL: u32 = 414;
const SYS_PWRITE_NOCANCEL: u32 = 415;
const SYS_POLL_NOCANCEL: u32 = 417;

const IOVEC_SIZE: u32 = 8;
const TIMEVAL_SIZE: u32 = 8;
const MAX_IOVEC_COUNT: usize = 1024;
const MAX_IO_BYTES: usize = 64 * 1024 * 1024;
const NANOSECONDS_PER_MICROSECOND: libc::c_long = 1_000;

const DARWIN_EINVAL: u32 = 22;
const DARWIN_ENOTTY: u32 = 25;
const DARWIN_OPEN_WRITE_BITS: u32 = 3 | 0x8 | 0x200 | 0x400;
const DARWIN_FIONREAD: u32 = 0x4004_667F;
const DARWIN_FIONBIO: u32 = 0x8004_667E;

const FCNTL_DUP_FD: i32 = 0;
const FCNTL_GET_FD: i32 = 1;
const FCNTL_SET_FD: i32 = 2;
const FCNTL_GET_FLAGS: i32 = 3;
const FCNTL_SET_FLAGS: i32 = 4;
const FCNTL_READ_AHEAD: i32 = 45;
const FCNTL_NO_CACHE: i32 = 48;
const FCNTL_FULL_FSYNC: i32 = 51;
const FCNTL_DUP_FD_CLOEXEC: i32 = 67;

const DARWIN_OPEN_FLAGS: [(u32, i32); 11] = [
    (0x4, libc::O_NONBLOCK),
    (0x8, libc::O_APPEND),
    (0x40, libc::O_ASYNC),
    (0x80, libc::O_SYNC),
    (0x100, libc::O_NOFOLLOW),
    (0x200, libc::O_CREAT),
    (0x400, libc::O_TRUNC),
    (0x800, libc::O_EXCL),
    (0x10_0000, libc::O_DIRECTORY),
    (0x100_0000, libc::O_CLOEXEC),
    (0x2_0000, libc::O_NOCTTY),
];

const HOST_STATUS_FLAGS: [(i32, u32); 4] = [
    (libc::O_NONBLOCK, 0x4),
    (libc::O_APPEND, 0x8),
    (libc::O_ASYNC, 0x40),
    (libc::O_SYNC, 0x80),
];

/// Handles a file-descriptor or filesystem BSD syscall, returning `None` if `number` is another group.
pub(super) fn dispatch_file_syscall(number: u32, args: [u32; 7]) -> Option<SyscallOutcome> {
    let outcome = match number {
        SYS_READ | SYS_READ_NOCANCEL => syscall_read(args[0] as i32, args[1], args[2]),
        SYS_WRITE | SYS_WRITE_NOCANCEL => syscall_write(args[0] as i32, args[1], args[2]),
        SYS_OPEN | SYS_OPEN_NOCANCEL => syscall_open(args[0], args[1], args[2]),
        SYS_CLOSE | SYS_CLOSE_NOCANCEL => checked_i32(unsafe { libc::close(args[0] as i32) }),
        SYS_LINK => two_paths(args[0], args[1], |old, new| unsafe {
            libc::link(old.as_ptr(), new.as_ptr())
        }),
        SYS_UNLINK => one_path(args[0], |path| unsafe { libc::unlink(path.as_ptr()) }),
        SYS_CHDIR => one_path(args[0], |path| unsafe { libc::chdir(path.as_ptr()) }),
        SYS_FCHDIR => checked_i32(unsafe { libc::fchdir(args[0] as i32) }),
        SYS_CHMOD => one_path(args[0], |path| unsafe { libc::chmod(path.as_ptr(), args[1]) }),
        SYS_FCHMOD => checked_i32(unsafe { libc::fchmod(args[0] as i32, args[1]) }),
        SYS_ACCESS => one_read_path(args[0], |path| unsafe { libc::access(path.as_ptr(), args[1] as i32) }),
        SYS_SYNC => {
            unsafe { libc::sync() };
            Ok((0, 0))
        }
        SYS_DUP => checked_i32(unsafe { libc::dup(args[0] as i32) }),
        SYS_DUP2 => checked_i32(unsafe { libc::dup2(args[0] as i32, args[1] as i32) }),
        SYS_PIPE => syscall_pipe(),
        SYS_IOCTL => syscall_ioctl(args[0] as i32, args[1], args[2]),
        SYS_SYMLINK => two_paths(args[0], args[1], |target, link| unsafe {
            libc::symlink(target.as_ptr(), link.as_ptr())
        }),
        SYS_READLINK => syscall_readlink(args[0], args[1], args[2]),
        SYS_UMASK => Ok((unsafe { libc::umask(args[0]) }, 0)),
        SYS_FCNTL | SYS_FCNTL_NOCANCEL => syscall_fcntl(args[0] as i32, args[1] as i32, args[2]),
        SYS_SELECT | SYS_SELECT_NOCANCEL => {
            metadata::syscall_select(args[0] as i32, args[1], args[2], args[3], args[4])
        }
        SYS_FSYNC | SYS_FSYNC_NOCANCEL => blocking_fd_call(|| unsafe { libc::fsync(args[0] as i32) }),
        SYS_FDATASYNC => blocking_fd_call(|| unsafe { libc::fdatasync(args[0] as i32) }),
        SYS_READV | SYS_READV_NOCANCEL => syscall_iovec(args[0] as i32, args[1], args[2] as i32, false),
        SYS_WRITEV | SYS_WRITEV_NOCANCEL => syscall_iovec(args[0] as i32, args[1], args[2] as i32, true),
        SYS_RENAME => two_paths(args[0], args[1], |old, new| unsafe {
            libc::rename(old.as_ptr(), new.as_ptr())
        }),
        SYS_FLOCK => blocking_fd_call(|| unsafe { libc::flock(args[0] as i32, args[1] as i32) }),
        SYS_MKDIR => one_path(args[0], |path| unsafe { libc::mkdir(path.as_ptr(), args[1]) }),
        SYS_RMDIR => one_path(args[0], |path| unsafe { libc::rmdir(path.as_ptr()) }),
        SYS_UTIMES => syscall_utimes(args[0], args[1]),
        SYS_FUTIMES => syscall_futimes(args[0] as i32, args[1]),
        SYS_PREAD | SYS_PREAD_NOCANCEL => {
            syscall_pread_write(args[0] as i32, args[1], args[2], packed_i64(args[3], args[4]), false)
        }
        SYS_PWRITE | SYS_PWRITE_NOCANCEL => {
            syscall_pread_write(args[0] as i32, args[1], args[2], packed_i64(args[3], args[4]), true)
        }
        SYS_STAT => metadata::syscall_path_stat(args[0], args[1], false, false),
        SYS_LSTAT => metadata::syscall_path_stat(args[0], args[1], true, false),
        SYS_FSTAT => metadata::syscall_fd_stat(args[0] as i32, args[1], false),
        SYS_STAT64 => metadata::syscall_path_stat(args[0], args[1], false, true),
        SYS_LSTAT64 => metadata::syscall_path_stat(args[0], args[1], true, true),
        SYS_FSTAT64 => metadata::syscall_fd_stat(args[0] as i32, args[1], true),
        SYS_LSEEK => syscall_lseek(args[0] as i32, packed_i64(args[1], args[2]), args[3] as i32),
        SYS_TRUNCATE => {
            let length = packed_i64(args[1], args[2]);
            one_path(args[0], |path| unsafe { libc::truncate(path.as_ptr(), length) })
        }
        SYS_FTRUNCATE => checked_i32(unsafe { libc::ftruncate(args[0] as i32, packed_i64(args[1], args[2])) }),
        SYS_POLL | SYS_POLL_NOCANCEL => metadata::syscall_poll(args[0], args[1], args[2] as i32),
        SYS_STATFS64 => metadata::syscall_statfs64(args[0], args[1]),
        SYS_FSTATFS64 => metadata::syscall_fstatfs64(args[0] as i32, args[1]),
        _ => return None,
    };
    Some(outcome)
}

fn host_open_flags(darwin: u32) -> i32 {
    let mut host = (darwin & 3) as i32;
    for (apple, linux) in DARWIN_OPEN_FLAGS {
        if darwin & apple != 0 {
            host |= linux;
        }
    }
    host
}

fn apple_status_flags(host: i32) -> u32 {
    let mut darwin = (host & 3) as u32;
    for (linux, apple) in HOST_STATUS_FLAGS {
        if host & linux != 0 {
            darwin |= apple;
        }
    }
    darwin
}

fn packed_i64(low: u32, high: u32) -> i64 {
    (u64::from(low) | (u64::from(high) << 32)) as i64
}

fn checked_i32(result: i32) -> SyscallOutcome {
    if result < 0 {
        Err(last_darwin_errno())
    } else {
        Ok((result as u32, 0))
    }
}

fn blocking_fd_call(work: impl FnOnce() -> i32) -> SyscallOutcome {
    let (result, errno) = runtime::without_gil(|| {
        let value = work();
        (value, last_darwin_errno())
    });
    if result < 0 {
        Err(errno)
    } else {
        Ok((result as u32, 0))
    }
}

fn one_path(path_address: u32, action: impl FnOnce(&CString) -> i32) -> SyscallOutcome {
    let path = read_cstring(path_address)?;
    checked_i32(action(&path))
}

fn one_read_path(path_address: u32, action: impl FnOnce(&CString) -> i32) -> SyscallOutcome {
    let path = crate::iphone_32bit::rewrite_read_path(read_cstring(path_address)?);
    checked_i32(action(&path))
}

fn two_paths(first: u32, second: u32, action: impl FnOnce(&CString, &CString) -> i32) -> SyscallOutcome {
    let first = read_cstring(first)?;
    let second = read_cstring(second)?;
    checked_i32(action(&first, &second))
}

fn syscall_read(descriptor: i32, buffer: u32, length: u32) -> SyscallOutcome {
    let clamped = (length as usize).min(MAX_IO_BYTES);
    check_mapped(buffer, clamped as u32)?;
    let mut owned = vec![0u8; clamped];
    let (result, errno) = runtime::without_gil(|| {
        let count = unsafe { libc::read(descriptor, owned.as_mut_ptr().cast(), owned.len()) };
        (count, last_darwin_errno())
    });
    if result < 0 {
        return Err(errno);
    }
    let count = result as usize;
    if count > 0 {
        check_mapped(buffer, count as u32)?;
        mem().write_bytes(buffer, &owned[..count]);
    }
    Ok((result as u32, 0))
}

fn syscall_write(descriptor: i32, buffer: u32, length: u32) -> SyscallOutcome {
    let clamped = (length as usize).min(MAX_IO_BYTES);
    check_mapped(buffer, clamped as u32)?;
    let owned = if clamped == 0 {
        Vec::new()
    } else {
        mem().bytes(buffer, clamped).to_vec()
    };
    let (result, errno) = runtime::without_gil(|| {
        let count = unsafe { libc::write(descriptor, owned.as_ptr().cast(), owned.len()) };
        (count, last_darwin_errno())
    });
    if result < 0 {
        Err(errno)
    } else {
        Ok((result as u32, 0))
    }
}

fn syscall_open(path_address: u32, flags: u32, mode: u32) -> SyscallOutcome {
    let path = read_cstring(path_address)?;
    let path = if flags & DARWIN_OPEN_WRITE_BITS == 0 {
        crate::iphone_32bit::rewrite_read_path(path)
    } else {
        path
    };
    let host_flags = host_open_flags(flags);
    blocking_fd_call(|| unsafe { libc::open(path.as_ptr(), host_flags, mode) })
}

/// BSD `pipe(2)` syscall returns the two descriptors in `(r0, r1)`.
fn syscall_pipe() -> SyscallOutcome {
    let mut pair = [0i32; 2];
    if unsafe { libc::pipe(pair.as_mut_ptr()) } < 0 {
        return Err(last_darwin_errno());
    }
    Ok((pair[0] as u32, pair[1] as u32))
}

fn syscall_lseek(descriptor: i32, offset: i64, whence: i32) -> SyscallOutcome {
    let position = unsafe { libc::lseek(descriptor, offset, whence) };
    if position < 0 {
        return Err(last_darwin_errno());
    }
    let raw = position as u64;
    Ok((raw as u32, (raw >> 32) as u32))
}

fn syscall_pread_write(descriptor: i32, buffer: u32, length: u32, offset: i64, is_write: bool) -> SyscallOutcome {
    let clamped = (length as usize).min(MAX_IO_BYTES);
    check_mapped(buffer, clamped as u32)?;
    if is_write {
        let owned = if clamped == 0 {
            Vec::new()
        } else {
            mem().bytes(buffer, clamped).to_vec()
        };
        let (result, errno) = runtime::without_gil(|| {
            let count = unsafe { libc::pwrite(descriptor, owned.as_ptr().cast(), owned.len(), offset) };
            (count, last_darwin_errno())
        });
        return if result < 0 { Err(errno) } else { Ok((result as u32, 0)) };
    }
    let mut owned = vec![0u8; clamped];
    let (result, errno) = runtime::without_gil(|| {
        let count = unsafe { libc::pread(descriptor, owned.as_mut_ptr().cast(), owned.len(), offset) };
        (count, last_darwin_errno())
    });
    if result < 0 {
        return Err(errno);
    }
    let count = result as usize;
    if count > 0 {
        check_mapped(buffer, count as u32)?;
        mem().write_bytes(buffer, &owned[..count]);
    }
    Ok((result as u32, 0))
}

fn syscall_readlink(path_address: u32, buffer: u32, length: u32) -> SyscallOutcome {
    let path = crate::iphone_32bit::rewrite_read_path(read_cstring(path_address)?);
    check_mapped(buffer, length)?;
    let count = unsafe { libc::readlink(path.as_ptr(), mem().host(buffer).cast(), length as usize) };
    if count < 0 {
        Err(last_darwin_errno())
    } else {
        Ok((count as u32, 0))
    }
}

fn syscall_ioctl(descriptor: i32, request: u32, argument: u32) -> SyscallOutcome {
    let host_request = match request {
        DARWIN_FIONREAD => libc::FIONREAD,
        DARWIN_FIONBIO => libc::FIONBIO,
        _ => return Err(DARWIN_ENOTTY),
    };
    check_mapped(argument, 4)?;
    checked_i32(unsafe { libc::ioctl(descriptor, host_request as _, mem().host(argument)) })
}

fn syscall_fcntl(descriptor: i32, command: i32, argument: u32) -> SyscallOutcome {
    match command {
        FCNTL_DUP_FD | FCNTL_GET_FD | FCNTL_SET_FD => {
            checked_i32(unsafe { libc::fcntl(descriptor, command, argument as i32) })
        }
        FCNTL_DUP_FD_CLOEXEC => checked_i32(unsafe { libc::fcntl(descriptor, libc::F_DUPFD_CLOEXEC, argument as i32) }),
        FCNTL_GET_FLAGS => {
            let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
            if flags < 0 {
                Err(last_darwin_errno())
            } else {
                Ok((apple_status_flags(flags), 0))
            }
        }
        FCNTL_SET_FLAGS => checked_i32(unsafe { libc::fcntl(descriptor, libc::F_SETFL, host_open_flags(argument)) }),
        FCNTL_READ_AHEAD | FCNTL_NO_CACHE | FCNTL_FULL_FSYNC => Ok((0, 0)),
        _ => Err(DARWIN_EINVAL),
    }
}

fn syscall_iovec(descriptor: i32, vectors_address: u32, count: i32, is_write: bool) -> SyscallOutcome {
    if count < 0 || count as usize > MAX_IOVEC_COUNT {
        return Err(DARWIN_EINVAL);
    }
    let count_u32 = count as u32;
    check_mapped(vectors_address, count_u32.saturating_mul(IOVEC_SIZE))?;
    let memory = mem();
    let mut spans = Vec::with_capacity(count as usize);
    let mut total_bytes = 0usize;
    for i in 0..count_u32 {
        let base = memory.read_u32(vectors_address + i * IOVEC_SIZE);
        let length = memory.read_u32(vectors_address + i * IOVEC_SIZE + 4);
        check_mapped(base, length)?;
        total_bytes = total_bytes.checked_add(length as usize).ok_or(DARWIN_EINVAL)?;
        if total_bytes > MAX_IO_BYTES {
            return Err(DARWIN_EINVAL);
        }
        spans.push((base, length as usize));
    }
    if is_write {
        let mut owned = Vec::with_capacity(total_bytes);
        for &(base, length) in &spans {
            if length > 0 {
                owned.extend_from_slice(memory.bytes(base, length));
            }
        }
        let (result, errno) = runtime::without_gil(|| {
            let written = unsafe { libc::write(descriptor, owned.as_ptr().cast(), owned.len()) };
            (written, last_darwin_errno())
        });
        return if result < 0 { Err(errno) } else { Ok((result as u32, 0)) };
    }
    let mut owned = vec![0u8; total_bytes];
    let (result, errno) = runtime::without_gil(|| {
        let received = unsafe { libc::read(descriptor, owned.as_mut_ptr().cast(), owned.len()) };
        (received, last_darwin_errno())
    });
    if result < 0 {
        return Err(errno);
    }
    let mut remaining = result as usize;
    let mut cursor = 0usize;
    for &(base, length) in &spans {
        if remaining == 0 {
            break;
        }
        let chunk = remaining.min(length);
        if chunk > 0 {
            check_mapped(base, chunk as u32)?;
            memory.write_bytes(base, &owned[cursor..cursor + chunk]);
            cursor += chunk;
            remaining -= chunk;
        }
    }
    Ok((result as u32, 0))
}

fn read_timevals(address: u32) -> Result<Option<[libc::timeval; 2]>, u32> {
    if address == 0 {
        return Ok(None);
    }
    check_mapped(address, TIMEVAL_SIZE * 2)?;
    let memory = mem();
    Ok(Some([
        libc::timeval {
            tv_sec: memory.read_u32(address) as i32 as libc::time_t,
            tv_usec: memory.read_u32(address + 4) as i32 as libc::suseconds_t,
        },
        libc::timeval {
            tv_sec: memory.read_u32(address + 8) as i32 as libc::time_t,
            tv_usec: memory.read_u32(address + 12) as i32 as libc::suseconds_t,
        },
    ]))
}

fn syscall_utimes(path_address: u32, times_address: u32) -> SyscallOutcome {
    let path = read_cstring(path_address)?;
    let times = read_timevals(times_address)?;
    let pointer = times.as_ref().map_or(std::ptr::null(), |pair| pair.as_ptr());
    checked_i32(unsafe { libc::utimes(path.as_ptr(), pointer) })
}

fn syscall_futimes(descriptor: i32, times_address: u32) -> SyscallOutcome {
    let times = read_timevals(times_address)?.map(|pair| {
        [
            libc::timespec {
                tv_sec: pair[0].tv_sec,
                tv_nsec: (pair[0].tv_usec as libc::c_long) * NANOSECONDS_PER_MICROSECOND,
            },
            libc::timespec {
                tv_sec: pair[1].tv_sec,
                tv_nsec: (pair[1].tv_usec as libc::c_long) * NANOSECONDS_PER_MICROSECOND,
            },
        ]
    });
    let pointer = times.as_ref().map_or(std::ptr::null(), |pair| pair.as_ptr());
    checked_i32(unsafe { libc::futimens(descriptor, pointer) })
}
