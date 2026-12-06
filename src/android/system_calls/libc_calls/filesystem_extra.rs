//! Extended POSIX filesystem, `*at`, `statvfs`, temporary-file, and zero-copy I/O handlers.
//!
//! Used by `super::handler`. Uses `super` errno and text helpers, `super::files_directories`
//! (`emulated_cpu_file`, `host_open_flags`, `host_pathconf_name`, `read_iovec_array`,
//! `write_stat32`, `write_statfs32`), and `crate::engine::runtime`.
//!
//! Translates ARM32 44-byte `struct statvfs`, 8-byte `struct timespec` pairs, 8-byte
//! `struct iovec` arrays, and 32-bit vs 64-bit offsets, releasing the guest lock around calls
//! that may block.
//!
//! Main parts, in order: `handler` dispatch (paths/`*at`, `statvfs`/temp files, allocation and
//! zero-copy I/O), and helper converters (`write_statvfs32`, `read_timespec_pair`).

use super::files_directories::{host_open_flags, host_pathconf_name, open_guest_path, path_limit, write_stat32};
use super::modern_io::read_iovec_array;
use super::storage_fallback::{
    run_creat, run_link_at, run_path_create, run_path_read, run_realpath, run_rename_at, run_temp_template,
};
use super::{checked, failed, guest_string_in_heap, host_text, last_errno, set_errno};
use crate::engine::memory::GuestMem;
use crate::engine::runtime::{self, mem, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

extern "C" {
    fn mkstemps(template: *mut libc::c_char, suffix_length: libc::c_int) -> libc::c_int;
    fn readahead(fd: libc::c_int, offset: libc::off64_t, count: libc::size_t) -> libc::ssize_t;
    fn dup3(old_fd: libc::c_int, new_fd: libc::c_int, flags: libc::c_int) -> libc::c_int;
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- open / creat / *at / metadata ----
        "creat" | "creat64" => handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.u32());
            run_creat(uc, path, mode as libc::mode_t)
        }),
        "openat" | "openat64" | "__openat" => handler!(|uc, args| {
            let (directory, path, flags, mode) = (args.i32(), args.u32(), args.u32(), args.u32());
            open_guest_path(uc, directory, path, flags, Some(mode))
        }),
        "__openat_2" => handler!(|uc, args| {
            let (directory, path, flags) = (args.i32(), args.u32(), args.u32());
            open_guest_path(uc, directory, path, flags, None)
        }),
        "fstatat" | "fstatat64" => handler!(|uc, args| {
            let (directory_fd, path, out, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            if out == 0 {
                return failed(uc, libc::EFAULT);
            }
            let mut info: libc::stat = unsafe { std::mem::zeroed() };
            let status = run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::fstatat(folder_fd, target, &mut info, flags)
            } as i64);
            if matches!(status, Ret::U32(0)) {
                write_stat32(mem(), out, &info);
            }
            status
        }),
        "fstatfs" | "fstatfs64" => {
            handler!(|uc, args| { filesystem_status(uc, Some(args.i32()), 0, LIBC_STATFS_SIZE, args.u32()) })
        }
        "__statfs64" => handler!(|uc, args| { filesystem_status(uc, None, args.u32(), args.u32(), args.u32()) }),
        "__fstatfs64" => handler!(|uc, args| { filesystem_status(uc, Some(args.i32()), 0, args.u32(), args.u32()) }),
        "statvfs" | "statvfs64" => handler!(|uc, args| {
            let (path, out) = (args.u32(), args.u32());
            if out == 0 {
                return failed(uc, libc::EFAULT);
            }
            let mut info: libc::statvfs = unsafe { std::mem::zeroed() };
            let status = run_path_read(
                uc,
                libc::AT_FDCWD,
                path,
                |_, target| unsafe { libc::statvfs(target, &mut info) } as i64,
            );
            if matches!(status, Ret::U32(0)) {
                write_statvfs32(mem(), out, &info);
            }
            status
        }),
        "fstatvfs" | "fstatvfs64" => handler!(|uc, args| {
            let (fd, out) = (args.i32(), args.u32());
            if out == 0 {
                return failed(uc, libc::EFAULT);
            }
            let mut info: libc::statvfs = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::fstatvfs(fd, &mut info) };
            if result == 0 {
                write_statvfs32(mem(), out, &info);
            }
            checked(uc, result as i64)
        }),
        "faccessat" => handler!(|uc, args| {
            let (directory_fd, path, mode, flags) = (args.i32(), args.u32(), args.i32(), args.i32());
            run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::faccessat(folder_fd, target, mode, flags)
            } as i64)
        }),
        "fchdir" => handler!(|uc, args| checked(uc, unsafe { libc::fchdir(args.i32()) } as i64)),
        "fchmodat" => handler!(|uc, args| {
            let (directory_fd, path, mode, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::fchmodat(folder_fd, target, mode as libc::mode_t, flags)
            } as i64)
        }),
        "chown" => handler!(|uc, args| {
            let (path, owner, group) = (args.u32(), args.u32(), args.u32());
            run_path_read(uc, libc::AT_FDCWD, path, |folder_fd, target| unsafe {
                libc::fchownat(folder_fd, target, owner, group, 0)
            } as i64)
        }),
        "lchown" => handler!(|uc, args| {
            let (path, owner, group) = (args.u32(), args.u32(), args.u32());
            run_path_read(uc, libc::AT_FDCWD, path, |folder_fd, target| unsafe {
                libc::fchownat(folder_fd, target, owner, group, libc::AT_SYMLINK_NOFOLLOW)
            } as i64)
        }),
        "fchownat" => handler!(|uc, args| {
            let (directory_fd, path, owner, group, flags) =
                (args.i32(), args.u32(), args.u32(), args.u32(), args.i32());
            run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::fchownat(folder_fd, target, owner, group, flags)
            } as i64)
        }),
        "fdatasync" => handler!(|uc, args| {
            let fd = args.i32();
            let (result, error) = without_gil(move || (unsafe { libc::fdatasync(fd) }, last_errno()));
            finish_errno_result(uc, result as i64, error)
        }),
        "sync" => handler!(|uc, args| {
            without_gil(|| unsafe { libc::sync() });
            Ret::Void
        }),
        "flock" => handler!(|uc, args| {
            let (fd, operation) = (args.i32(), args.i32());
            let (result, error) = without_gil(move || (unsafe { libc::flock(fd, operation) }, last_errno()));
            finish_errno_result(uc, result as i64, error)
        }),
        "fpathconf" => handler!(|uc, args| {
            let (fd, name) = (args.i32(), args.u32());
            let Some(host) = host_pathconf_name(name) else {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            };
            path_limit(uc, || unsafe { libc::fpathconf(fd, host) })
        }),
        "futimens" => handler!(|uc, args| {
            let (fd, times) = (args.i32(), args.u32());
            let host_times = read_timespec_pair(times);
            let pointer = host_times.as_ref().map_or(std::ptr::null(), |pair| pair.as_ptr());
            checked(uc, unsafe { libc::futimens(fd, pointer) } as i64)
        }),
        "utimensat" => handler!(|uc, args| {
            let (directory_fd, path, times, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            let host_times = read_timespec_pair(times);
            let pointer = host_times.as_ref().map_or(std::ptr::null(), |pair| pair.as_ptr());
            run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::utimensat(folder_fd, target, pointer, flags)
            } as i64)
        }),
        "link" => handler!(|uc, args| {
            let (existing, created) = (args.u32(), args.u32());
            run_link_at(uc, libc::AT_FDCWD, existing, libc::AT_FDCWD, created, 0)
        }),
        "linkat" => handler!(|uc, args| {
            let (old_directory_fd, old_path, new_directory_fd, new_path, flags) =
                (args.i32(), args.u32(), args.i32(), args.u32(), args.i32());
            run_link_at(uc, old_directory_fd, old_path, new_directory_fd, new_path, flags)
        }),
        // Android shared storage disallows symlinks; keep symlink creation out of the overlay.
        "symlink" => handler!(|uc, args| {
            let (target, link_path) = (args.u32(), args.u32());
            checked(uc, unsafe { libc::symlink(host_text(target), host_text(link_path)) }
                as i64)
        }),
        "symlinkat" => handler!(|uc, args| {
            let (target, directory_fd, link_path) = (args.u32(), args.i32(), args.u32());
            checked(
                uc,
                unsafe { libc::symlinkat(host_text(target), directory_fd, host_text(link_path)) } as i64,
            )
        }),
        "unlinkat" => handler!(|uc, args| {
            let (directory_fd, path, flags) = (args.i32(), args.u32(), args.i32());
            run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::unlinkat(folder_fd, target, flags)
            } as i64)
        }),
        "renameat" => handler!(|uc, args| {
            let (old_directory_fd, old_path, new_directory_fd, new_path) =
                (args.i32(), args.u32(), args.i32(), args.u32());
            run_rename_at(uc, old_directory_fd, old_path, new_directory_fd, new_path)
        }),
        "mkdirat" => handler!(|uc, args| {
            let (directory_fd, path, mode) = (args.i32(), args.u32(), args.u32());
            run_path_create(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::mkdirat(folder_fd, target, mode as libc::mode_t)
            } as i64)
        }),
        "mkfifo" => {
            handler!(|uc, args| {
                let (path, mode) = (args.u32(), args.u32());
                run_path_create(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                    libc::mkfifo(target, mode as libc::mode_t)
                } as i64)
            })
        }
        "mknod" => handler!(|uc, args| {
            let (path, mode, device) = (args.u32(), args.u32(), args.u32());
            run_path_create(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::mknod(target, mode as libc::mode_t, device as libc::dev_t)
            } as i64)
        }),
        "mknodat" => handler!(|uc, args| {
            let (directory_fd, path, mode, device) = (args.i32(), args.u32(), args.u32(), args.u32());
            run_path_create(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::mknodat(folder_fd, target, mode as libc::mode_t, device as libc::dev_t)
            } as i64)
        }),
        "readlinkat" => handler!(|uc, args| {
            let (directory_fd, path, buffer, size) = (args.i32(), args.u32(), args.u32(), args.u32());
            let host_buffer = host_text(buffer);
            if !host_buffer.is_null() && size > 0 {
                crate::engine::write_watch::prepare_kernel_write(host_buffer as usize, size as usize);
            }
            run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::readlinkat(folder_fd, target, host_buffer, size as usize)
            } as i64)
        }),
        "realpath" => handler!(|uc, args| {
            let (path, resolved_out) = (args.u32(), args.u32());
            let mut host_buffer = [0u8; libc::PATH_MAX as usize];
            let pointer = run_realpath(uc, path, host_buffer.as_mut_ptr().cast());
            if pointer.is_null() {
                return Ret::U32(0);
            }
            let bytes = unsafe { std::ffi::CStr::from_ptr(pointer) }.to_bytes();
            if resolved_out == 0 {
                return Ret::U32(guest_string_in_heap(bytes));
            }
            let length = bytes.len().min(libc::PATH_MAX as usize - 1);
            mem().write_bytes(resolved_out, &bytes[..length]);
            mem().write_u8(resolved_out + length as u32, 0);
            Ret::U32(resolved_out)
        }),
        "mkdtemp" => handler!(|uc, args| {
            let template = args.u32();
            if run_temp_template(uc, template, 0, |pointer| {
                if unsafe { libc::mkdtemp(pointer) }.is_null() {
                    -1
                } else {
                    0
                }
            })
            .is_none()
            {
                return Ret::U32(0);
            }
            Ret::U32(template)
        }),
        "mkstemp64" => handler!(|uc, args| {
            let template = args.u32();
            match run_temp_template(uc, template, 0, |pointer| unsafe { libc::mkstemp(pointer) } as i64) {
                Some(fd) => Ret::U32(fd as u32),
                None => Ret::U32(u32::MAX),
            }
        }),
        "mkstemps" => handler!(|uc, args| {
            let (template, suffix_length) = (args.u32(), args.i32());
            if suffix_length < 0 {
                return failed(uc, libc::EINVAL);
            }
            match run_temp_template(uc, template, suffix_length as usize, |pointer| unsafe {
                mkstemps(pointer, suffix_length)
            } as i64)
            {
                Some(fd) => Ret::U32(fd as u32),
                None => Ret::U32(u32::MAX),
            }
        }),
        "truncate64" => {
            handler!(|uc, args| {
                let (path, length) = (args.u32(), args.i64());
                run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                    libc::truncate(target, length as libc::off_t)
                } as i64)
            })
        }

        // ---- allocation, fadvise, zero-copy I/O, dup3, pipe2 ----
        "fallocate" => handler!(|uc, args| {
            let (fd, mode, offset, length) = (args.i32(), args.i32(), args.i32(), args.i32());
            checked(
                uc,
                unsafe { libc::fallocate(fd, mode, offset as libc::off_t, length as libc::off_t) } as i64,
            )
        }),
        "fallocate64" => handler!(|uc, args| {
            let (fd, mode, offset, length) = (args.i32(), args.i32(), args.i64(), args.i64());
            checked(
                uc,
                unsafe { libc::fallocate(fd, mode, offset as libc::off_t, length as libc::off_t) } as i64,
            )
        }),
        "posix_fallocate" => handler!(|uc, args| {
            let (fd, offset, length) = (args.i32(), args.i32(), args.i32());
            let status = unsafe { libc::posix_fallocate(fd, offset as libc::off_t, length as libc::off_t) };
            Ret::U32(runtime::guest_errno(status) as u32)
        }),
        "posix_fallocate64" => handler!(|uc, args| {
            let (fd, offset, length) = (args.i32(), args.i64(), args.i64());
            let status = unsafe { libc::posix_fallocate(fd, offset as libc::off_t, length as libc::off_t) };
            Ret::U32(runtime::guest_errno(status) as u32)
        }),
        "posix_fadvise" => handler!(|uc, args| {
            let (fd, offset, length, advice) = (args.i32(), args.i32(), args.i32(), args.i32());
            let status = unsafe { libc::posix_fadvise(fd, offset as libc::off_t, length as libc::off_t, advice) };
            Ret::U32(runtime::guest_errno(status) as u32)
        }),
        "posix_fadvise64" => handler!(|uc, args| {
            let (fd, offset, length, advice) = (args.i32(), args.i64(), args.i64(), args.i32());
            let status = unsafe { libc::posix_fadvise(fd, offset as libc::off_t, length as libc::off_t, advice) };
            Ret::U32(runtime::guest_errno(status) as u32)
        }),
        "readahead" => handler!(|uc, args| {
            let (fd, offset, count) = (args.i32(), args.i64(), args.u32());
            checked(uc, unsafe { readahead(fd, offset as libc::off64_t, count as usize) }
                as i64)
        }),
        "readv" => handler!(|uc, args| {
            let (fd, vector, count) = (args.i32(), args.u32(), args.i32());
            let parts = match read_iovec_array(vector, count) {
                Ok(parts) => parts,
                Err(error) => {
                    set_errno(uc, error);
                    return Ret::U32(u32::MAX);
                }
            };
            for part in &parts {
                crate::engine::write_watch::prepare_kernel_write(part.iov_base as usize, part.iov_len);
            }
            let (result, error) = without_gil(|| {
                let got = unsafe { libc::readv(fd, parts.as_ptr(), parts.len() as i32) };
                (got as i64, last_errno())
            });
            finish_errno_result(uc, result, error)
        }),
        "sendfile" => handler!(|uc, args| handle_sendfile(uc, args.i32(), args.i32(), args.u32(), args.u32(), false)),
        "sendfile64" => {
            handler!(|uc, args| handle_sendfile(uc, args.i32(), args.i32(), args.u32(), args.u32(), true))
        }
        "splice" => handler!(|uc, args| {
            let (input_fd, input_offset, output_fd, output_offset, length, flags) =
                (args.i32(), args.u32(), args.i32(), args.u32(), args.u32(), args.u32());
            let input_pointer = mem().host_or_null(input_offset) as usize;
            let output_pointer = mem().host_or_null(output_offset) as usize;
            let (result, error) = without_gil(move || {
                let moved = unsafe {
                    libc::splice(
                        input_fd,
                        input_pointer as *mut libc::loff_t,
                        output_fd,
                        output_pointer as *mut libc::loff_t,
                        length as usize,
                        flags,
                    )
                };
                (moved as i64, last_errno())
            });
            finish_errno_result(uc, result, error)
        }),
        "vmsplice" => handler!(|uc, args| {
            let (fd, vector, count, flags) = (args.i32(), args.u32(), args.u32(), args.u32());
            let parts = match read_iovec_array(vector, count as i32) {
                Ok(parts) => parts,
                Err(error) => {
                    set_errno(uc, error);
                    return Ret::U32(u32::MAX);
                }
            };
            let (result, error) = without_gil(|| {
                let moved = unsafe { libc::vmsplice(fd, parts.as_ptr(), parts.len(), flags) };
                (moved as i64, last_errno())
            });
            finish_errno_result(uc, result, error)
        }),
        "tee" => handler!(|uc, args| {
            let (input_fd, output_fd, length, flags) = (args.i32(), args.i32(), args.u32(), args.u32());
            let (result, error) = without_gil(move || {
                let moved = unsafe { libc::tee(input_fd, output_fd, length as usize, flags) };
                (moved as i64, last_errno())
            });
            finish_errno_result(uc, result, error)
        }),
        "dup3" => handler!(|uc, args| {
            let (old_fd, new_fd, flags) = (args.i32(), args.i32(), args.u32());
            if old_fd != new_fd {
                super::ashmem::note_close(new_fd);
            }
            let duplicated = unsafe { dup3(old_fd, new_fd, flags as i32) };
            super::ashmem::note_duplicate(old_fd, duplicated);
            checked(uc, duplicated as i64)
        }),
        "pipe2" => handler!(|uc, args| {
            let (out, flags) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::pipe2(mem().host_or_null(out).cast(), host_open_flags(flags)) } as i64,
            )
        }),
        _ => None,
    }
}

pub(super) const KERNEL_STATFS_SIZE: u32 = 84;
pub(super) const LIBC_STATFS_SIZE: u32 = 88;

/// Both ARM size arguments are accepted. The raw kernel layout ends at byte 84.
pub(super) fn filesystem_status(uc: &Uc, fd: Option<i32>, path: u32, size: u32, out: u32) -> Ret {
    if !matches!(size, KERNEL_STATFS_SIZE | LIBC_STATFS_SIZE) {
        return failed(uc, libc::EINVAL);
    }
    if !crate::engine::memory::layout().mapped(out, u64::from(out) + u64::from(KERNEL_STATFS_SIZE)) {
        return failed(uc, libc::EFAULT);
    }
    let mut info: libc::statfs = unsafe { std::mem::zeroed() };
    let status = match fd {
        Some(fd) => checked(uc, unsafe { libc::fstatfs(fd, &mut info) } as i64),
        None => run_path_read(
            uc,
            libc::AT_FDCWD,
            path,
            |_, target| unsafe { libc::statfs(target, &mut info) } as i64,
        ),
    };
    if matches!(status, Ret::U32(0)) {
        write_statfs32(mem(), out, &info);
    }
    status
}

fn finish_errno_result(uc: &Uc, result: i64, error: i32) -> Ret {
    if result < 0 {
        set_errno(uc, error);
    }
    Ret::U32(result as i32 as u32)
}

fn handle_sendfile(uc: &Uc, output_fd: i32, input_fd: i32, offset_address: u32, count: u32, wide: bool) -> Ret {
    let mut host_offset = if offset_address == 0 {
        0
    } else if wide {
        mem().read_u64(offset_address) as i64 as libc::off_t
    } else {
        mem().read_u32(offset_address) as i32 as libc::off_t
    };
    let (result, error) = without_gil(|| {
        let pointer = if offset_address != 0 {
            &mut host_offset as *mut libc::off_t
        } else {
            std::ptr::null_mut()
        };
        let sent = unsafe { libc::sendfile(output_fd, input_fd, pointer, count as usize) };
        (sent as i64, last_errno())
    });
    if offset_address != 0 && result >= 0 {
        if wide {
            mem().write_u64(offset_address, host_offset as u64);
        } else {
            mem().write_u32(offset_address, host_offset as i32 as u32);
        }
    }
    finish_errno_result(uc, result, error)
}

/// Writes host `struct statvfs` into bionic ARM32's 44-byte `struct statvfs` / `statvfs64`.
/// Writes a host `struct statfs` as bionic ARM32's 88-byte `struct statfs` / `statfs64`.
fn write_statfs32(memory: GuestMem, out: u32, info: &libc::statfs) {
    // The ARM kernel copies 84 bytes, even when userspace includes four bytes of tail padding.
    memory.write_bytes(out, &[0; KERNEL_STATFS_SIZE as usize]);
    memory.write_u32(out, info.f_type as u32);
    memory.write_u32(out + 4, info.f_bsize as u32);
    for (i, count) in [info.f_blocks, info.f_bfree, info.f_bavail, info.f_files, info.f_ffree]
        .into_iter()
        .enumerate()
    {
        memory.write_u64(out + 8 + i as u32 * 8, count as u64);
    }
    let fsid: [i32; 2] = unsafe { std::mem::transmute(info.f_fsid) };
    memory.write_u32(out + 48, fsid[0] as u32);
    memory.write_u32(out + 52, fsid[1] as u32);
    memory.write_u32(out + 56, info.f_namelen as u32);
    memory.write_u32(out + 60, info.f_frsize as u32);
    memory.write_u32(out + 64, statfs_flags(info));
}

fn statfs_flags(info: &libc::statfs) -> u32 {
    #[cfg(target_os = "android")]
    {
        info.f_flags as u32
    }
    #[cfg(not(target_os = "android"))]
    {
        // Rust's libc crate packs glibc's `f_flags` into the first word after `f_frsize`.
        let pointer = std::ptr::from_ref(info).cast::<u8>();
        let offset = std::mem::offset_of!(libc::statfs, f_frsize) + std::mem::size_of_val(&info.f_frsize);
        unsafe { *pointer.add(offset).cast::<libc::__fsword_t>() as u32 }
    }
}

fn write_statvfs32(memory: GuestMem, out: u32, info: &libc::statvfs) {
    let fields = [
        info.f_bsize as u32,
        info.f_frsize as u32,
        info.f_blocks as u32,
        info.f_bfree as u32,
        info.f_bavail as u32,
        info.f_files as u32,
        info.f_ffree as u32,
        info.f_favail as u32,
        info.f_fsid as u32,
        info.f_flag as u32,
        info.f_namemax as u32,
    ];
    for (index, value) in fields.into_iter().enumerate() {
        memory.write_u32(out + index as u32 * 4, value);
    }
}

fn read_timespec_pair(address: u32) -> Option<[libc::timespec; 2]> {
    if address == 0 {
        return None;
    }
    let memory = mem();
    let read_one = |at: u32| libc::timespec {
        tv_sec: memory.read_u32(at) as i32 as libc::time_t,
        tv_nsec: memory.read_u32(at + 4) as i32 as libc::c_long,
    };
    Some([read_one(address), read_one(address + 8)])
}
