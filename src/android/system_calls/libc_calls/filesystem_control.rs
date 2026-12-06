//! File descriptor control (`fcntl`), mounts, memory locking, extended attributes, and raw shims.
//!
//! Used by `super::handler` and `super::files_directories` (`handle_fcntl`). Uses `super` errno
//! and text helpers, `super::files_directories` (`guest_open_flags`, `host_open_flags`), and
//! `crate::engine::runtime`.
//!
//! Translates ARM32 `F_GETFL`/`F_SETFL` open flag bits, 16-byte `struct flock` and 32-byte
//! `struct flock64` advisory locks (releasing the guest lock for blocking waits), extended
//! attribute buffers, and raw Linux `_llseek`/`getcwd` return conventions.
//!
//! Main parts, in order: ARM32 `fcntl` lock constants, `handler` dispatch (mounts, memory locking,
//! extended attributes, raw shims), and `handle_fcntl`.

use super::files_directories::{guest_open_flags, host_open_flags};
use super::storage_fallback::run_path_read;
use super::{checked, failed, host_text, last_errno, set_errno, sync_errno};
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret, Uc};
use crate::engine::write_watch;
use crate::handler;

const ARM_FCNTL_GET_LOCK64: i32 = 12;
const ARM_FCNTL_SET_LOCK64: i32 = 13;
const ARM_FCNTL_SET_LOCK_WAIT64: i32 = 14;
const LINUX_FCNTL_SET_PIPE_SIZE: i32 = 1031;
const LINUX_FCNTL_GET_PIPE_SIZE: i32 = 1032;
const LINUX_FCNTL_ADD_SEALS: i32 = 1033;
const LINUX_FCNTL_GET_SEALS: i32 = 1034;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- mounts, IPC key, and memory locking ----
        "chroot" => handler!(|uc, args| checked(uc, unsafe { libc::chroot(host_text(args.u32())) } as i64)),
        "mount" => handler!(|uc, args| {
            let (source, target, filesystem, flags, data) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            checked(uc, unsafe {
                libc::mount(
                    host_text(source),
                    host_text(target),
                    host_text(filesystem),
                    flags as libc::c_ulong,
                    mem().host_or_null(data).cast(),
                )
            } as i64)
        }),
        "umount" => handler!(|uc, args| checked(uc, unsafe { libc::umount(host_text(args.u32())) } as i64)),
        "umount2" => handler!(|uc, args| {
            let (target, flags) = (args.u32(), args.i32());
            checked(uc, unsafe { libc::umount2(host_text(target), flags) } as i64)
        }),
        "ftok" => handler!(|uc, args| {
            let (path, project_id) = (args.u32(), args.i32());
            let mut info: libc::stat = unsafe { std::mem::zeroed() };
            let status = run_path_read(uc, libc::AT_FDCWD, path, |folder_fd, target| unsafe {
                libc::fstatat(folder_fd, target, &mut info, 0)
            } as i64);
            if !matches!(status, Ret::U32(0)) {
                return Ret::U32(u32::MAX);
            }
            let key = (((project_id as u32) & 0xFF) << 24)
                | (((info.st_dev as u32) & 0xFF) << 16)
                | ((info.st_ino as u32) & 0xFFFF);
            Ret::U32(key)
        }),
        "mlock" => handler!(|uc, args| {
            let (address, length) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::mlock(mem().host_or_null(address).cast(), length as usize) } as i64,
            )
        }),
        "munlock" => handler!(|uc, args| {
            let (address, length) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::munlock(mem().host_or_null(address).cast(), length as usize) } as i64,
            )
        }),
        "mlockall" => handler!(|uc, args| checked(uc, unsafe { libc::mlockall(args.i32()) } as i64)),
        "munlockall" => handler!(|uc, args| checked(uc, unsafe { libc::munlockall() } as i64)),
        "mincore" => handler!(|uc, args| {
            let (address, length, vector) = (args.u32(), args.u32(), args.u32());
            let host_vector = mem().host_or_null(vector);
            if !host_vector.is_null() && length > 0 {
                let page_bytes = crate::engine::memory::PAGE as usize;
                let pages = (length as usize).saturating_add(page_bytes - 1) / page_bytes;
                write_watch::prepare_kernel_write(host_vector as usize, pages);
            }
            checked(
                uc,
                unsafe { libc::mincore(mem().host_or_null(address).cast(), length as usize, host_vector) } as i64,
            )
        }),
        "msync" => handler!(|uc, args| {
            let (address, length, flags) = (args.u32(), args.u32(), args.i32());
            let host_address = mem().host_or_null(address) as usize;
            let (result, error) = without_gil(move || {
                let status = unsafe { libc::msync(host_address as *mut libc::c_void, length as usize, flags) };
                (status, last_errno())
            });
            if result < 0 {
                set_errno(uc, error);
            }
            Ret::U32(result as u32)
        }),

        // ---- extended attributes ----
        "getxattr" => handler!(|uc, args| {
            let (path, attribute, value, size) = (args.u32(), args.u32(), args.u32(), args.u32());
            let host_value = mem().host_or_null(value);
            if !host_value.is_null() && size > 0 {
                write_watch::prepare_kernel_write(host_value as usize, size as usize);
            }
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::getxattr(target, host_text(attribute), host_value.cast(), size as usize)
            } as i64)
        }),
        "lgetxattr" => handler!(|uc, args| {
            let (path, attribute, value, size) = (args.u32(), args.u32(), args.u32(), args.u32());
            let host_value = mem().host_or_null(value);
            if !host_value.is_null() && size > 0 {
                write_watch::prepare_kernel_write(host_value as usize, size as usize);
            }
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::lgetxattr(target, host_text(attribute), host_value.cast(), size as usize)
            } as i64)
        }),
        "fgetxattr" => handler!(|uc, args| {
            let (fd, attribute, value, size) = (args.i32(), args.u32(), args.u32(), args.u32());
            let host_value = mem().host_or_null(value);
            if !host_value.is_null() && size > 0 {
                write_watch::prepare_kernel_write(host_value as usize, size as usize);
            }
            checked(
                uc,
                unsafe { libc::fgetxattr(fd, host_text(attribute), host_value.cast(), size as usize) } as i64,
            )
        }),
        "setxattr" => handler!(|uc, args| {
            let (path, attribute, value, size, flags) = (args.u32(), args.u32(), args.u32(), args.u32(), args.i32());
            let host_value = mem().host_or_null(value).cast();
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::setxattr(target, host_text(attribute), host_value, size as usize, flags)
            } as i64)
        }),
        "lsetxattr" => handler!(|uc, args| {
            let (path, attribute, value, size, flags) = (args.u32(), args.u32(), args.u32(), args.u32(), args.i32());
            let host_value = mem().host_or_null(value).cast();
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::lsetxattr(target, host_text(attribute), host_value, size as usize, flags)
            } as i64)
        }),
        "fsetxattr" => handler!(|uc, args| {
            let (fd, attribute, value, size, flags) = (args.i32(), args.u32(), args.u32(), args.u32(), args.i32());
            checked(uc, unsafe {
                libc::fsetxattr(
                    fd,
                    host_text(attribute),
                    mem().host_or_null(value).cast(),
                    size as usize,
                    flags,
                )
            } as i64)
        }),
        "listxattr" => handler!(|uc, args| {
            let (path, list, size) = (args.u32(), args.u32(), args.u32());
            let host_list = host_text(list);
            if !host_list.is_null() && size > 0 {
                write_watch::prepare_kernel_write(host_list as usize, size as usize);
            }
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::listxattr(target, host_list, size as usize)
            } as i64)
        }),
        "llistxattr" => handler!(|uc, args| {
            let (path, list, size) = (args.u32(), args.u32(), args.u32());
            let host_list = host_text(list);
            if !host_list.is_null() && size > 0 {
                write_watch::prepare_kernel_write(host_list as usize, size as usize);
            }
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::llistxattr(target, host_list, size as usize)
            } as i64)
        }),
        "flistxattr" => handler!(|uc, args| {
            let (fd, list, size) = (args.i32(), args.u32(), args.u32());
            let host_list = host_text(list);
            if !host_list.is_null() && size > 0 {
                write_watch::prepare_kernel_write(host_list as usize, size as usize);
            }
            checked(uc, unsafe { libc::flistxattr(fd, host_list, size as usize) } as i64)
        }),
        "removexattr" => handler!(|uc, args| {
            let (path, attribute) = (args.u32(), args.u32());
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::removexattr(target, host_text(attribute))
            } as i64)
        }),
        "lremovexattr" => handler!(|uc, args| {
            let (path, attribute) = (args.u32(), args.u32());
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::lremovexattr(target, host_text(attribute))
            } as i64)
        }),
        "fremovexattr" => handler!(|uc, args| {
            let (fd, attribute) = (args.i32(), args.u32());
            checked(uc, unsafe { libc::fremovexattr(fd, host_text(attribute)) } as i64)
        }),

        // ---- bionic raw filesystem syscall shims ----
        // Raw Linux ARM32 `_llseek(fd, offset_high, offset_low, result_out, whence)`.
        "__llseek" => handler!(|uc, args| {
            let (fd, offset_high, offset_low, result_out, whence) =
                (args.i32(), args.u32(), args.u32(), args.u32(), args.i32());
            if result_out == 0 {
                return failed(uc, libc::EFAULT);
            }
            let offset = (((offset_high as u64) << 32) | (offset_low as u64)) as i64;
            let moved = unsafe { libc::lseek(fd, offset as libc::off_t, whence) } as i64;
            if moved < 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            mem().write_u64(result_out, moved as u64);
            Ret::U32(0)
        }),
        // Raw Linux `getcwd` syscall returns byte count including NUL (or -1 with errno).
        "__getcwd" => handler!(|uc, args| {
            let (buffer, size) = (args.u32(), args.u32());
            let host_buffer = mem().host_or_null(buffer);
            if !host_buffer.is_null() && size > 0 {
                write_watch::prepare_kernel_write(host_buffer as usize, size as usize);
            }
            checked(uc, unsafe {
                libc::syscall(libc::SYS_getcwd, host_buffer, size as usize)
            })
        }),
        _ => None,
    }
}

/// Dispatches `fcntl` / `__fcntl64`, translating open flags and 32/64-bit `flock` structs.
pub(super) fn handle_fcntl(uc: &Uc, fd: i32, command: i32, argument: u32) -> Ret {
    match command {
        libc::F_GETFL => {
            let result = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if result < 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            Ret::U32(guest_open_flags(result))
        }
        libc::F_SETFL => checked(uc, unsafe { libc::fcntl(fd, libc::F_SETFL, host_open_flags(argument)) }
            as i64),
        libc::F_DUPFD
        | libc::F_GETFD
        | libc::F_SETFD
        | libc::F_SETOWN
        | libc::F_GETOWN
        | libc::F_DUPFD_CLOEXEC
        | LINUX_FCNTL_SET_PIPE_SIZE
        | LINUX_FCNTL_GET_PIPE_SIZE
        | LINUX_FCNTL_ADD_SEALS
        | LINUX_FCNTL_GET_SEALS => checked(uc, unsafe { libc::fcntl(fd, command, argument as libc::c_int) } as i64),
        libc::F_GETLK | libc::F_SETLK | libc::F_SETLKW => handle_flock_command(uc, fd, command, argument, false),
        ARM_FCNTL_GET_LOCK64 | ARM_FCNTL_SET_LOCK64 | ARM_FCNTL_SET_LOCK_WAIT64 => {
            let host_command = match command {
                ARM_FCNTL_GET_LOCK64 => libc::F_GETLK,
                ARM_FCNTL_SET_LOCK64 => libc::F_SETLK,
                _ => libc::F_SETLKW,
            };
            handle_flock_command(uc, fd, host_command, argument, true)
        }
        _ => {
            set_errno(uc, libc::EINVAL);
            Ret::U32(u32::MAX)
        }
    }
}

fn handle_flock_command(uc: &Uc, fd: i32, host_command: i32, argument: u32, wide: bool) -> Ret {
    if argument == 0 {
        set_errno(uc, libc::EFAULT);
        return Ret::U32(u32::MAX);
    }
    let memory = mem();
    let mut lock = if wide {
        libc::flock {
            l_type: memory.read_u16(argument) as i16,
            l_whence: memory.read_u16(argument + 2) as i16,
            l_start: memory.read_u64(argument + 8) as i64 as libc::off_t,
            l_len: memory.read_u64(argument + 16) as i64 as libc::off_t,
            l_pid: memory.read_u32(argument + 24) as i32,
        }
    } else {
        libc::flock {
            l_type: memory.read_u16(argument) as i16,
            l_whence: memory.read_u16(argument + 2) as i16,
            l_start: memory.read_u32(argument + 4) as i32 as libc::off_t,
            l_len: memory.read_u32(argument + 8) as i32 as libc::off_t,
            l_pid: memory.read_u32(argument + 12) as i32,
        }
    };
    let (result, error) = if host_command == libc::F_SETLKW {
        without_gil(|| {
            let status = unsafe { libc::fcntl(fd, host_command, &mut lock) };
            (status, last_errno())
        })
    } else {
        let status = unsafe { libc::fcntl(fd, host_command, &mut lock) };
        (status, last_errno())
    };
    if result < 0 {
        set_errno(uc, error);
        return Ret::U32(u32::MAX);
    }
    if host_command == libc::F_GETLK {
        memory.write_u16(argument, lock.l_type as u16);
        memory.write_u16(argument + 2, lock.l_whence as u16);
        if wide {
            memory.write_u64(argument + 8, lock.l_start as u64);
            memory.write_u64(argument + 16, lock.l_len as u64);
            memory.write_u32(argument + 24, lock.l_pid as u32);
        } else {
            memory.write_u32(argument + 4, lock.l_start as i32 as u32);
            memory.write_u32(argument + 8, lock.l_len as i32 as u32);
            memory.write_u32(argument + 12, lock.l_pid as u32);
        }
    }
    Ret::U32(result as u32)
}
