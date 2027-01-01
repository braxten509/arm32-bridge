//! File-status, filesystem-status, `poll`, and `select` BSD syscalls for 32-bit Apple programs.
//!
//! Used by `super::files::dispatch_file_syscall`. Uses `crate::engine::runtime`, host `libc`,
//! and `super::{check_mapped, last_darwin_errno, read_cstring, SyscallOutcome}`.
//!
//! Main parts, in order: Darwin layout constants, `stat`/`stat64`/`statfs64` handlers and struct
//! writers, and GIL-releasing `poll`/`select` handlers with owned buffer copies.

use crate::engine::runtime::{self, mem};

use super::{check_mapped, last_darwin_errno, read_cstring, SyscallOutcome};

const STAT64_SIZE: u32 = 108;
const STAT32_SIZE: u32 = 96;
const STATFS64_SIZE: u32 = 2168;
const POLLFD_SIZE: u32 = 8;
const TIMEVAL_SIZE: u32 = 8;
const MAX_SELECT_FDS: i32 = 1024;
const FD_SET_BYTES: u32 = 128;

const DARWIN_EINVAL: u32 = 22;
const DARWIN_POLLWRBAND: i16 = 0x100;
const HFS_TYPE: u32 = 0x11;
const HFS_JOURNALED_SUBTYPE: u32 = 1;
const MNT_RDONLY: u32 = 0x1;
const MNT_NOSUID: u32 = 0x8;
const MNT_LOCAL: u32 = 0x1000;
const MNT_JOURNALED: u32 = 0x80_0000;

/// Handles `SYS_stat`, `SYS_lstat`, `SYS_stat64`, and `SYS_lstat64`.
pub(super) fn syscall_path_stat(path_address: u32, out: u32, no_follow: bool, is_stat64: bool) -> SyscallOutcome {
    let path = crate::iphone_32bit::rewrite_read_path(read_cstring(path_address)?);
    check_mapped(out, if is_stat64 { STAT64_SIZE } else { STAT32_SIZE })?;
    let mut host_stat: libc::stat = unsafe { std::mem::zeroed() };
    let result = if no_follow {
        unsafe { libc::lstat(path.as_ptr(), &mut host_stat) }
    } else {
        unsafe { libc::stat(path.as_ptr(), &mut host_stat) }
    };
    if result < 0 {
        return Err(last_darwin_errno());
    }
    if is_stat64 {
        write_darwin_stat64(out, &host_stat);
    } else {
        write_darwin_stat32(out, &host_stat);
    }
    Ok((0, 0))
}

/// Handles `SYS_fstat` and `SYS_fstat64`.
pub(super) fn syscall_fd_stat(descriptor: i32, out: u32, is_stat64: bool) -> SyscallOutcome {
    check_mapped(out, if is_stat64 { STAT64_SIZE } else { STAT32_SIZE })?;
    let mut host_stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut host_stat) } < 0 {
        return Err(last_darwin_errno());
    }
    if is_stat64 {
        write_darwin_stat64(out, &host_stat);
    } else {
        write_darwin_stat32(out, &host_stat);
    }
    Ok((0, 0))
}

/// Handles `SYS_statfs64`.
pub(super) fn syscall_statfs64(path_address: u32, out: u32) -> SyscallOutcome {
    let path = read_cstring(path_address)?;
    check_mapped(out, STATFS64_SIZE)?;
    let mut host_fs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut host_fs) } < 0 {
        return Err(last_darwin_errno());
    }
    write_darwin_statfs64(out, &host_fs);
    Ok((0, 0))
}

/// Handles `SYS_fstatfs64`.
pub(super) fn syscall_fstatfs64(descriptor: i32, out: u32) -> SyscallOutcome {
    check_mapped(out, STATFS64_SIZE)?;
    let mut host_fs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatvfs(descriptor, &mut host_fs) } < 0 {
        return Err(last_darwin_errno());
    }
    write_darwin_statfs64(out, &host_fs);
    Ok((0, 0))
}

/// Handles `SYS_poll` and `SYS_poll_nocancel`.
pub(super) fn syscall_poll(list: u32, count: u32, timeout: i32) -> SyscallOutcome {
    let total_bytes = count.checked_mul(POLLFD_SIZE).ok_or(DARWIN_EINVAL)?;
    check_mapped(list, total_bytes)?;
    let memory = mem();
    let mut descriptors: Vec<libc::pollfd> = (0..count)
        .map(|i| {
            let events = memory.read_u16(list + i * POLLFD_SIZE + 4) as i16;
            libc::pollfd {
                fd: memory.read_u32(list + i * POLLFD_SIZE) as i32,
                events: (events & !DARWIN_POLLWRBAND)
                    | if events & DARWIN_POLLWRBAND != 0 {
                        libc::POLLWRBAND
                    } else {
                        0
                    },
                revents: 0,
            }
        })
        .collect();
    let (result, errno, descriptors) = runtime::without_gil(move || {
        let ready = unsafe { libc::poll(descriptors.as_mut_ptr(), descriptors.len() as libc::nfds_t, timeout) };
        (ready, last_darwin_errno(), descriptors)
    });
    if result < 0 {
        return Err(errno);
    }
    check_mapped(list, total_bytes)?;
    for (i, descriptor) in descriptors.iter().enumerate() {
        let host = descriptor.revents;
        let darwin = (host & !(libc::POLLWRNORM | libc::POLLWRBAND))
            | if host & libc::POLLWRNORM != 0 { libc::POLLOUT } else { 0 }
            | if host & libc::POLLWRBAND != 0 {
                DARWIN_POLLWRBAND
            } else {
                0
            };
        memory.write_u16(list + i as u32 * POLLFD_SIZE + 6, darwin as u16);
    }
    Ok((result as u32, 0))
}

/// Handles `SYS_select` and `SYS_select_nocancel` with owned `fd_set` copies while GIL is dropped.
pub(super) fn syscall_select(
    count: i32,
    read_set: u32,
    write_set: u32,
    error_set: u32,
    timeout: u32,
) -> SyscallOutcome {
    if !(0..=MAX_SELECT_FDS).contains(&count) {
        return Err(DARWIN_EINVAL);
    }
    let mut read_owned = read_fd_set(read_set)?;
    let mut write_owned = read_fd_set(write_set)?;
    let mut error_owned = read_fd_set(error_set)?;
    let mut time = if timeout != 0 {
        check_mapped(timeout, TIMEVAL_SIZE)?;
        let memory = mem();
        Some(libc::timeval {
            tv_sec: memory.read_u32(timeout) as i32 as libc::time_t,
            tv_usec: memory.read_u32(timeout + 4) as i32 as libc::suseconds_t,
        })
    } else {
        None
    };
    let (result, errno) = runtime::without_gil(|| {
        let read_pointer = read_owned.as_mut().map_or(std::ptr::null_mut(), |set| set as *mut _);
        let write_pointer = write_owned.as_mut().map_or(std::ptr::null_mut(), |set| set as *mut _);
        let error_pointer = error_owned.as_mut().map_or(std::ptr::null_mut(), |set| set as *mut _);
        let timeout_pointer = time.as_mut().map_or(std::ptr::null_mut(), |value| value as *mut _);
        let ready = unsafe { libc::select(count, read_pointer, write_pointer, error_pointer, timeout_pointer) };
        (ready, last_darwin_errno())
    });
    if result < 0 {
        return Err(errno);
    }
    for (guest_set, owned) in [
        (read_set, read_owned.as_ref()),
        (write_set, write_owned.as_ref()),
        (error_set, error_owned.as_ref()),
    ] {
        write_fd_set(guest_set, owned)?;
    }
    Ok((result as u32, 0))
}

fn read_fd_set(address: u32) -> Result<Option<libc::fd_set>, u32> {
    if address == 0 {
        return Ok(None);
    }
    check_mapped(address, FD_SET_BYTES)?;
    let mut raw: libc::fd_set = unsafe { std::mem::zeroed() };
    let memory = mem();
    let bytes = memory.bytes(address, FD_SET_BYTES as usize);
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            (&mut raw as *mut libc::fd_set).cast::<u8>(),
            bytes.len(),
        );
    }
    Ok(Some(raw))
}

fn write_fd_set(address: u32, owned: Option<&libc::fd_set>) -> Result<(), u32> {
    if let Some(raw) = owned {
        check_mapped(address, FD_SET_BYTES)?;
        let slice =
            unsafe { std::slice::from_raw_parts((raw as *const libc::fd_set).cast::<u8>(), FD_SET_BYTES as usize) };
        mem().write_bytes(address, slice);
    }
    Ok(())
}

/// Writes a host `libc::stat` into guest memory using Darwin armv7's 64-bit-inode `struct stat64` layout.
fn write_darwin_stat64(guest: u32, file_stat: &libc::stat) {
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(guest), 0, STAT64_SIZE as usize) };
    memory.write_u32(guest, file_stat.st_dev as u32);
    memory.write_u16(guest + 4, file_stat.st_mode as u16);
    memory.write_u16(guest + 6, file_stat.st_nlink as u16);
    memory.write_u64(guest + 8, file_stat.st_ino as u64);
    memory.write_u32(guest + 16, file_stat.st_uid);
    memory.write_u32(guest + 20, file_stat.st_gid);
    memory.write_u32(guest + 24, file_stat.st_rdev as u32);
    let times = [
        (file_stat.st_atime, file_stat.st_atime_nsec),
        (file_stat.st_mtime, file_stat.st_mtime_nsec),
        (file_stat.st_ctime, file_stat.st_ctime_nsec),
        (file_stat.st_ctime, file_stat.st_ctime_nsec),
    ];
    for (i, (seconds, nanoseconds)) in times.iter().enumerate() {
        memory.write_u32(guest + 28 + i as u32 * 8, *seconds as u32);
        memory.write_u32(guest + 32 + i as u32 * 8, *nanoseconds as u32);
    }
    memory.write_u64(guest + 60, file_stat.st_size as u64);
    memory.write_u64(guest + 68, file_stat.st_blocks as u64);
    memory.write_u32(guest + 76, file_stat.st_blksize as u32);
}

/// Writes legacy 32-bit-inode Darwin `struct stat` (96 bytes) for `SYS_stat`/`fstat`/`lstat`.
fn write_darwin_stat32(guest: u32, file_stat: &libc::stat) {
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(guest), 0, STAT32_SIZE as usize) };
    memory.write_u32(guest, file_stat.st_dev as u32);
    memory.write_u32(guest + 4, file_stat.st_ino as u32);
    memory.write_u16(guest + 8, file_stat.st_mode as u16);
    memory.write_u16(guest + 10, file_stat.st_nlink as u16);
    memory.write_u32(guest + 12, file_stat.st_uid);
    memory.write_u32(guest + 16, file_stat.st_gid);
    memory.write_u32(guest + 20, file_stat.st_rdev as u32);
    let times = [
        (file_stat.st_atime, file_stat.st_atime_nsec),
        (file_stat.st_mtime, file_stat.st_mtime_nsec),
        (file_stat.st_ctime, file_stat.st_ctime_nsec),
    ];
    for (i, (seconds, nanoseconds)) in times.iter().enumerate() {
        memory.write_u32(guest + 24 + i as u32 * 8, *seconds as u32);
        memory.write_u32(guest + 28 + i as u32 * 8, *nanoseconds as u32);
    }
    memory.write_u64(guest + 48, file_stat.st_size as u64);
    memory.write_u64(guest + 56, file_stat.st_blocks as u64);
    memory.write_u32(guest + 64, file_stat.st_blksize as u32);
}

fn write_darwin_statfs64(out: u32, host: &libc::statvfs) {
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(out), 0, STATFS64_SIZE as usize) };
    memory.write_u32(out, host.f_frsize as u32);
    memory.write_u32(out + 4, host.f_bsize as u32);
    for (i, count) in [host.f_blocks, host.f_bfree, host.f_bavail, host.f_files, host.f_ffree]
        .iter()
        .enumerate()
    {
        memory.write_u64(out + 8 + i as u32 * 8, *count as u64);
    }
    memory.write_u32(out + 48, host.f_fsid as u32);
    memory.write_u32(out + 52, (host.f_fsid >> 32) as u32);
    memory.write_u32(out + 60, HFS_TYPE);
    let flags = MNT_LOCAL
        | MNT_JOURNALED
        | if host.f_flag & libc::ST_RDONLY != 0 {
            MNT_RDONLY
        } else {
            0
        }
        | if host.f_flag & libc::ST_NOSUID != 0 {
            MNT_NOSUID
        } else {
            0
        };
    memory.write_u32(out + 64, flags);
    memory.write_u32(out + 68, HFS_JOURNALED_SUBTYPE);
    for (offset, text) in [(72, "hfs"), (88, "/private/var"), (1112, "/dev/disk0s1s2")] {
        memory.write_bytes(out + offset, text.as_bytes());
    }
}
