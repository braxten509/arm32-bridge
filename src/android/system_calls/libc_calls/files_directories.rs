//! POSIX file descriptors, paths, stat metadata, directories, and `/proc/cpuinfo` emulation.
//!
//! Used by `super::handler` and `super::stdio_streams` (`emulated_cpu_file`). Uses `super`
//! errno/text helpers and `crate::engine::{memory, runtime}`.
//!
//! Translates ARM32 `open()` flag bits, 104-byte `struct stat`, `struct statfs`, `struct dirent`,
//! `struct iovec`, and `utime`/`utimes` structures to and from 64-bit host libc layouts.
//!
//! Main parts, in order: `emulated_cpu_file`, `handler` dispatch (file descriptors, path ops,
//! stat/poll, directories), and ARM32 structure conversion helpers.

use super::storage_fallback::{run_open_at, run_opendir, run_path_create, run_path_read, run_rename_at};
use super::{blocking, checked, clear_errno, failed, host_text, last_errno, set_errno, sync_errno};
use crate::engine::memory::{layout, GuestMem};
use crate::engine::runtime::{self, mem, shared, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

pub(super) const KERNEL_STATFS_SIZE: u32 = 84;
pub(super) const LIBC_STATFS_SIZE: u32 = 88;
pub(super) const DIRENT_SIZE: u32 = 280;
pub(super) const DIRENT_NAME: u32 = 19;

pub(super) fn emulated_cpu_file(path: u32) -> Option<i32> {
    if path == 0 {
        return None;
    }
    let contents = match mem().string(path).as_str() {
        "/proc/cpuinfo" => cpuinfo_text().into_bytes(),
        "/proc/self/auxv" => vec![0; 8],
        _ => return None,
    };
    let fd = unsafe { libc::memfd_create(c"cpu".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    let written = unsafe { libc::write(fd, contents.as_ptr().cast(), contents.len()) };
    if written != contents.len() as isize || unsafe { libc::lseek(fd, 0, libc::SEEK_SET) } != 0 {
        unsafe { libc::close(fd) };
        return None;
    }
    Some(fd)
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // fd_set is an array of 32-bit words for the guest.
        "__FD_SET_chk" => handler!(|uc, args| {
            let (fd, set) = (args.u32(), args.u32());
            let word = set + fd / 32 * 4;
            mem().write_u32(word, mem().read_u32(word) | 1 << (fd % 32));
            Ret::Void
        }),
        "__FD_ISSET_chk" => handler!(|uc, args| {
            let (fd, set) = (args.u32(), args.u32());
            Ret::U32(mem().read_u32(set + fd / 32 * 4) >> (fd % 32) & 1)
        }),
        "__open_2" => handler!(|uc, args| {
            let (path, flags) = (args.u32(), args.u32());
            open_guest_path(uc, libc::AT_FDCWD, path, flags, None)
        }),
        "open" | "open64" => handler!(|uc, args| {
            let (path, flags, mode) = (args.u32(), args.u32(), args.u32());
            open_guest_path(uc, libc::AT_FDCWD, path, flags, Some(mode))
        }),
        // The _chk forms add a buffer size after the same arguments.
        "read" | "__read_chk" => handler!(|uc, args| {
            let (fd, buffer, length) = (args.i32(), args.u32(), args.u32());
            let buffer = mem().host_or_null(buffer);
            blocking(uc, || unsafe { libc::read(fd, buffer.cast(), length as usize) } as i64)
        }),
        "write" | "__write_chk" => handler!(|uc, args| {
            let (fd, buffer, length) = (args.i32(), args.u32(), args.u32());
            let buffer = mem().host_or_null(buffer);
            blocking(uc, || unsafe { libc::write(fd, buffer.cast(), length as usize) } as i64)
        }),
        "writev" => handler!(|uc, args| {
            // struct iovec is { pointer, length }: 8 bytes here, 16 on the phone.
            let (fd, vector, count) = (args.i32(), args.u32(), args.i32());
            let parts = match read_iovec_array(vector, count) {
                Ok(parts) => parts,
                Err(error) => {
                    set_errno(uc, error);
                    return Ret::U32(u32::MAX);
                }
            };
            blocking(uc, || unsafe { libc::writev(fd, parts.as_ptr(), count) } as i64)
        }),
        "close" => handler!(|uc, args| checked(uc, unsafe { libc::close(args.i32()) } as i64)),
        "lseek" => handler!(|uc, args| {
            let (fd, offset, whence) = (args.i32(), args.i32(), args.i32());
            checked(uc, unsafe { libc::lseek(fd, offset as libc::off_t, whence) } as i64)
        }),
        "lseek64" => handler!(|uc, args| {
            let (fd, offset, whence) = (args.i32(), args.i64(), args.i32());
            let result = unsafe { libc::lseek(fd, offset as libc::off_t, whence) } as i64;
            if result < 0 {
                sync_errno(uc);
            }
            Ret::U64(result as u64)
        }),
        "pread" => handler!(|uc, args| {
            let (fd, buffer, length, offset) = (args.i32(), args.u32(), args.u32(), args.i32());
            checked(
                uc,
                unsafe { libc::pread(fd, mem().host(buffer).cast(), length as usize, offset as libc::off_t) } as i64,
            )
        }),
        "pread64" => handler!(|uc, args| {
            let (fd, buffer, length, offset) = (args.i32(), args.u32(), args.u32(), args.i64());
            checked(
                uc,
                unsafe { libc::pread(fd, mem().host(buffer).cast(), length as usize, offset as libc::off_t) } as i64,
            )
        }),
        "pwrite" => handler!(|uc, args| {
            let (fd, buffer, length, offset) = (args.i32(), args.u32(), args.u32(), args.i32());
            checked(
                uc,
                unsafe { libc::pwrite(fd, mem().host(buffer).cast(), length as usize, offset as libc::off_t) } as i64,
            )
        }),
        "pwrite64" => handler!(|uc, args| {
            let (fd, buffer, length, offset) = (args.i32(), args.u32(), args.u32(), args.i64());
            checked(
                uc,
                unsafe { libc::pwrite(fd, mem().host(buffer).cast(), length as usize, offset as libc::off_t) } as i64,
            )
        }),
        "ftruncate" => handler!(|uc, args| {
            let (fd, length) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::ftruncate(fd, length as libc::off_t) } as i64)
        }),
        "ftruncate64" => handler!(|uc, args| {
            let (fd, length) = (args.i32(), args.i64());
            checked(uc, unsafe { libc::ftruncate(fd, length as libc::off_t) } as i64)
        }),
        "truncate" => {
            handler!(|uc, args| {
                let (path, length) = (args.u32(), args.i32());
                run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                    libc::truncate(target, length as libc::off_t)
                } as i64)
            })
        }
        "fsync" => handler!(|uc, args| checked(uc, unsafe { libc::fsync(args.i32()) } as i64)),
        "rmdir" => handler!(|uc, args| {
            run_path_read(
                uc,
                libc::AT_FDCWD,
                args.u32(),
                |_, target| unsafe { libc::rmdir(target) } as i64,
            )
        }),
        "access" => handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.i32());
            run_path_read(
                uc,
                libc::AT_FDCWD,
                path,
                |_, target| unsafe { libc::access(target, mode) } as i64,
            )
        }),
        "mkdir" => {
            handler!(|uc, args| {
                let (path, mode) = (args.u32(), args.u32());
                run_path_create(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                    libc::mkdir(target, mode as libc::mode_t)
                } as i64)
            })
        }
        "chdir" => handler!(|uc, args| {
            run_path_read(
                uc,
                libc::AT_FDCWD,
                args.u32(),
                |_, target| unsafe { libc::chdir(target) } as i64,
            )
        }),
        "chmod" => handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.u32());
            run_path_read(
                uc,
                libc::AT_FDCWD,
                path,
                |_, target| unsafe { libc::chmod(target, mode as libc::mode_t) } as i64,
            )
        }),
        "unlink" => handler!(|uc, args| {
            run_path_read(
                uc,
                libc::AT_FDCWD,
                args.u32(),
                |_, target| unsafe { libc::unlink(target) } as i64,
            )
        }),
        "remove" => handler!(|uc, args| {
            run_path_read(
                uc,
                libc::AT_FDCWD,
                args.u32(),
                |_, target| unsafe { libc::remove(target) } as i64,
            )
        }),
        "rename" => handler!(|uc, args| {
            let (from, to) = (args.u32(), args.u32());
            run_rename_at(uc, libc::AT_FDCWD, from, libc::AT_FDCWD, to)
        }),
        "umask" => handler!(|uc, args| Ret::U32(unsafe { libc::umask(args.u32() as libc::mode_t) } as u32)),
        "mkstemp" => handler!(|uc, args| checked(uc, unsafe { libc::mkstemp(host_text(args.u32())) } as i64)),
        "statfs" | "statfs64" => handler!(|uc, args| {
            super::filesystem_extra::filesystem_status(uc, None, args.u32(), LIBC_STATFS_SIZE, args.u32())
        }),
        // utime(path, times): times is { time_t actime, modtime } with 32-bit time_t, or null for now.
        "utime" => handler!(|uc, args| {
            let (path, times) = (args.u32(), args.u32());
            let host_times = (times != 0).then(|| libc::utimbuf {
                actime: mem().read_u32(times) as i32 as libc::time_t,
                modtime: mem().read_u32(times + 4) as i32 as libc::time_t,
            });
            let pointer = host_times
                .as_ref()
                .map_or(std::ptr::null(), |value| value as *const libc::utimbuf);
            run_path_read(
                uc,
                libc::AT_FDCWD,
                path,
                |_, target| unsafe { libc::utime(target, pointer) } as i64,
            )
        }),
        // utimes(path, times): two 32-bit timevals (access, then modification), or null for now.
        "utimes" => handler!(|uc, args| {
            let (path, times) = (args.u32(), args.u32());
            let read = |at: u32| libc::timeval {
                tv_sec: mem().read_u32(at) as i32 as libc::time_t,
                tv_usec: mem().read_u32(at + 4) as i32 as libc::suseconds_t,
            };
            let host_times = (times != 0).then(|| [read(times), read(times + 8)]);
            let pointer = host_times.as_ref().map_or(std::ptr::null(), |values| values.as_ptr());
            run_path_read(
                uc,
                libc::AT_FDCWD,
                path,
                |_, target| unsafe { libc::utimes(target, pointer) } as i64,
            )
        }),
        "fchmod" => handler!(|uc, args| {
            let (fd, mode) = (args.i32(), args.u32());
            checked(uc, unsafe { libc::fchmod(fd, mode as libc::mode_t) } as i64)
        }),
        "fchown" => handler!(|uc, args| {
            let (fd, owner, group) = (args.i32(), args.u32(), args.u32());
            checked(uc, unsafe { libc::fchown(fd, owner, group) } as i64)
        }),
        "pathconf" => handler!(|uc, args| {
            let (path, name) = (args.u32(), args.u32());
            let Some(host) = host_pathconf_name(name) else {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            };
            let path = host_text(path);
            path_limit(uc, || unsafe { libc::pathconf(path, host) })
        }),
        "fnmatch" => handler!(|uc, args| {
            let (pattern, text, flags) = (args.u32(), args.u32(), args.u32());
            // bionic flag bits: NOESCAPE 1, PATHNAME 2, PERIOD 4, LEADING_DIR 8, CASEFOLD 16.
            let host_flags = [
                (1, libc::FNM_NOESCAPE),
                (2, libc::FNM_PATHNAME),
                (4, libc::FNM_PERIOD),
                (16, libc::FNM_CASEFOLD),
            ]
            .into_iter()
            .filter(|&(bit, _)| flags & bit != 0)
            .fold(0, |all, (_, host)| all | host);
            let result = unsafe { libc::fnmatch(host_text(pattern), host_text(text), host_flags) };
            // FNM_NOMATCH is 1 on bionic.
            Ret::U32(if result == 0 { 0 } else { 1 })
        }),
        "stat" | "stat64" => handler!(|uc, args| stat_guest_path(uc, args.u32(), args.u32(), false)),
        "lstat" | "lstat64" => handler!(|uc, args| stat_guest_path(uc, args.u32(), args.u32(), true)),
        "fstat" | "fstat64" => handler!(|uc, args| {
            let (fd, out) = (args.i32(), args.u32());
            if out == 0 {
                return failed(uc, libc::EFAULT);
            }
            let mut info: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::fstat(fd, &mut info) };
            if result == 0 {
                write_stat32(mem(), out, &info);
            }
            checked(uc, result as i64)
        }),
        "fcntl" | "__fcntl64" => handler!(|uc, args| {
            let (fd, command, argument) = (args.i32(), args.i32(), args.u32());
            super::filesystem_control::handle_fcntl(uc, fd, command, argument)
        }),
        "dup" => handler!(|uc, args| checked(uc, unsafe { libc::dup(args.i32()) } as i64)),
        "dup2" => handler!(|uc, args| {
            let (from, to) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::dup2(from, to) } as i64)
        }),
        "pipe" => handler!(|uc, args| {
            let out = args.u32();
            checked(uc, unsafe { libc::pipe(mem().host_or_null(out).cast()) } as i64)
        }),
        "poll" => handler!(|uc, args| {
            let (fds, count, timeout) = (args.u32(), args.u32(), args.i32());
            poll_descriptors(uc, fds, count, timeout)
        }),
        "readlink" => handler!(|uc, args| {
            let (path, buffer, size) = (args.u32(), args.u32(), args.u32());
            run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
                libc::readlink(target, host_text(buffer), size as usize)
            } as i64)
        }),
        "isatty" => handler!(|uc, args| Ret::U32((unsafe { libc::isatty(args.i32()) } == 1) as u32)),
        "getcwd" => handler!(|uc, args| {
            let (buffer, size) = (args.u32(), args.u32());
            getcwd_into(uc, buffer, size)
        }),
        "opendir" => handler!(|uc, args| {
            let directory = run_opendir(uc, args.u32());
            if directory.is_null() {
                return Ret::U32(0);
            }
            directory_handle(uc, directory)
        }),
        "readdir" | "readdir64" => handler!(|uc, args| {
            let handle = args.u32();
            let Some(&(directory, buffer)) = shared().state.directories.get(&handle) else {
                set_errno(uc, libc::EBADF);
                return Ret::U32(0);
            };
            clear_errno();
            let entry = unsafe { libc::readdir(directory as *mut libc::DIR) };
            if entry.is_null() {
                let error = last_errno();
                if error != 0 {
                    set_errno(uc, error);
                }
                return Ret::U32(0);
            }
            write_dirent(buffer, unsafe { &*entry });
            Ret::U32(buffer)
        }),
        // readdir_r(directory, entry, result): fills the caller's entry; *result is it, or null at the end.
        "readdir_r" | "readdir64_r" => handler!(|uc, args| {
            let (handle, out, result) = (args.u32(), args.u32(), args.u32());
            let Some(&(directory, _)) = shared().state.directories.get(&handle) else {
                return Ret::U32(libc::EBADF as u32);
            };
            clear_errno();
            let entry = unsafe { libc::readdir(directory as *mut libc::DIR) };
            if entry.is_null() {
                let error = last_errno();
                mem().write_u32(result, 0);
                return Ret::U32(runtime::guest_errno(error) as u32);
            } else {
                write_dirent(out, unsafe { &*entry });
                mem().write_u32(result, out);
            }
            Ret::U32(0)
        }),
        "rewinddir" => handler!(|uc, args| {
            let found = shared().state.directories.get(&args.u32()).copied();
            if let Some((directory, _)) = found {
                unsafe { libc::rewinddir(directory as *mut libc::DIR) };
            }
            Ret::Void
        }),
        "closedir" => handler!(|uc, args| {
            let handle = args.u32();
            let removed = shared().state.directories.remove(&handle);
            match removed {
                Some((directory, _)) => {
                    let status = checked(uc, unsafe { libc::closedir(directory as *mut libc::DIR) } as i64);
                    runtime::heap().free(handle);
                    status
                }
                None => failed(uc, libc::EBADF),
            }
        }),
        _ => None,
    }
}

/// ARM32 open() flag bits that differ from the host's numbering.
const ARM_OPEN_DIRECTORY: u32 = 0o40000;
const ARM_OPEN_NOFOLLOW: u32 = 0o100000;
const ARM_OPEN_DIRECT: u32 = 0o200000;
const ARM_OPEN_LARGEFILE: u32 = 0o400000;

/// Converts ARM32 `open()` / `fcntl(F_SETFL)` flag bits into host Linux flag bits.
pub(super) fn host_open_flags(flags: u32) -> i32 {
    let mut host = (flags & !(ARM_OPEN_DIRECTORY | ARM_OPEN_NOFOLLOW | ARM_OPEN_DIRECT | ARM_OPEN_LARGEFILE)) as i32;
    if flags & ARM_OPEN_DIRECTORY != 0 {
        host |= libc::O_DIRECTORY;
    }
    if flags & ARM_OPEN_NOFOLLOW != 0 {
        host |= libc::O_NOFOLLOW;
    }
    if flags & ARM_OPEN_DIRECT != 0 {
        host |= libc::O_DIRECT;
    }
    host
}

/// Converts host `fcntl(F_GETFL)` flag bits back into ARM32 flag bits.
pub(super) fn guest_open_flags(flags: i32) -> u32 {
    // LP64 libc may define O_LARGEFILE as zero, but F_GETFL returns the kernel bit.
    #[cfg(any(target_arch = "arm", target_arch = "aarch64"))]
    const KERNEL_LARGEFILE: i32 = ARM_OPEN_LARGEFILE as i32;
    #[cfg(not(any(target_arch = "arm", target_arch = "aarch64")))]
    const KERNEL_LARGEFILE: i32 = 0o100000;
    let translated_mask = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_DIRECT | KERNEL_LARGEFILE;
    let mut guest = (flags & !translated_mask) as u32;
    if flags & KERNEL_LARGEFILE != 0 {
        guest |= ARM_OPEN_LARGEFILE;
    }
    if flags & libc::O_DIRECTORY != 0 {
        guest |= ARM_OPEN_DIRECTORY;
    }
    if flags & libc::O_NOFOLLOW != 0 {
        guest |= ARM_OPEN_NOFOLLOW;
    }
    if flags & libc::O_DIRECT != 0 {
        guest |= ARM_OPEN_DIRECT;
    }
    guest
}

/// Reads an array of 8-byte ARM32 `struct iovec` entries into host `libc::iovec` structs.
pub(super) fn read_iovec_array(vector: u32, count: i32) -> Result<Vec<libc::iovec>, i32> {
    const MAX_IOVEC_COUNT: i32 = 1024;
    if !(0..=MAX_IOVEC_COUNT).contains(&count) {
        return Err(libc::EINVAL);
    }
    if !layout().mapped(vector, u64::from(vector) + count as u64 * 8) {
        return Err(libc::EFAULT);
    }
    let memory = mem();
    Ok((0..count as u32)
        .map(|index| libc::iovec {
            iov_base: memory.host_or_null(memory.read_u32(vector + index * 8)).cast(),
            iov_len: memory.read_u32(vector + index * 8 + 4) as usize,
        })
        .collect())
}

fn cpuinfo_text() -> String {
    let processors = std::thread::available_parallelism().map_or(1, |count| count.get());
    let mut text = String::new();
    for processor in 0..processors {
        text.push_str(&format!(
            "processor\t: {processor}\nmodel name\t: ARMv7 Processor rev 0 (v7l)\nBogoMIPS\t: 38.40\n\
             Features\t: half thumb fastmult vfp edsp neon vfpv3 tls vfpv4 idiva idivt vfpd32 lpae\n\
             CPU implementer\t: 0x41\nCPU architecture: 7\nCPU variant\t: 0x0\nCPU part\t: 0xc0f\n\
             CPU revision\t: 0\n\n"
        ));
    }
    text.push_str("Hardware\t: arm32-bridge\nRevision\t: 0000\nSerial\t\t: 0000000000000000\n");
    text
}

pub(super) fn open_guest_path(uc: &mut Uc, directory: i32, path: u32, flags: u32, mode: Option<u32>) -> Ret {
    let flags = host_open_flags(flags);
    if mode.is_none() && (flags & libc::O_CREAT != 0 || flags & libc::O_TMPFILE == libc::O_TMPFILE) {
        runtime::stop_with_fault(uc, "open called without a required file mode".into());
        return Ret::U32(u32::MAX);
    }
    if let Some(fd) = emulated_cpu_file(path) {
        return Ret::U32(fd as u32);
    }
    run_open_at(uc, directory, path, flags, mode.unwrap_or(0))
}

fn stat_guest_path(uc: &Uc, path: u32, out: u32, no_follow: bool) -> Ret {
    if out == 0 {
        return failed(uc, libc::EFAULT);
    }
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    let status = run_path_read(uc, libc::AT_FDCWD, path, |_, target| unsafe {
        if no_follow {
            libc::lstat(target, &mut info)
        } else {
            libc::stat(target, &mut info)
        }
    } as i64);
    if matches!(status, Ret::U32(0)) {
        write_stat32(mem(), out, &info);
    }
    status
}

/// A successful pathconf query may return -1 and leave the caller's errno alone.
pub(super) fn path_limit(uc: &Uc, query: impl FnOnce() -> libc::c_long) -> Ret {
    clear_errno();
    let value = query();
    if value == -1 && last_errno() != 0 {
        sync_errno(uc);
    }
    Ret::U32(value.clamp(i32::MIN as libc::c_long, i32::MAX as libc::c_long) as u32)
}

/// The guest DIR pointer also owns the buffer used by readdir.
pub(super) fn directory_handle(uc: &Uc, directory: *mut libc::DIR) -> Ret {
    let handle = runtime::heap().calloc(1, DIRENT_SIZE);
    if handle == 0 {
        unsafe { libc::closedir(directory) };
        set_errno(uc, libc::ENOMEM);
    } else {
        shared().state.directories.insert(handle, (directory as usize, handle));
    }
    Ret::U32(handle)
}

/// Maps bionic's `_PC_*` pathconf constants (0..20) to the host C library's numbering.
pub(super) fn host_pathconf_name(name: u32) -> Option<i32> {
    #[cfg(target_os = "android")]
    {
        (name < 20).then_some(name as i32)
    }
    #[cfg(not(target_os = "android"))]
    {
        [13, 0, 1, 2, 3, 4, 5, 20, 18, 14, 15, 16, 17, 19, 6, 7, 8, 10, 11, 9]
            .get(name as usize)
            .copied()
    }
}

/// Writes a host `struct statfs` as bionic ARM32's 88-byte `struct statfs` / `statfs64`.
pub(super) fn write_statfs32(memory: GuestMem, out: u32, info: &libc::statfs) {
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

/// Writes a host directory entry as a bionic ARM32 dirent: u64 d_ino, i64 d_off, u16 d_reclen,
/// u8 d_type, char d_name[256].
pub(super) fn write_dirent(buffer: u32, entry: &libc::dirent) {
    let memory = mem();
    memory.write_u64(buffer, entry.d_ino as u64);
    memory.write_u64(buffer + 8, entry.d_off as u64);
    memory.write_u16(buffer + 16, DIRENT_SIZE as u16);
    memory.write_u8(buffer + 18, entry.d_type);
    let name = unsafe { std::ffi::CStr::from_ptr(entry.d_name.as_ptr()) }.to_bytes();
    let length = name.len().min(255);
    memory.write_bytes(buffer + DIRENT_NAME, &name[..length]);
    memory.write_u8(buffer + DIRENT_NAME + length as u32, 0);
}

/// Writes a host `struct stat` as bionic ARM32's 104-byte `struct stat`.
pub(super) fn write_stat32(memory: GuestMem, guest: u32, info: &libc::stat) {
    unsafe { std::ptr::write_bytes(memory.host(guest), 0, 104) };
    memory.write_u64(guest, info.st_dev as u64);
    memory.write_u32(guest + 12, info.st_ino as u32);
    memory.write_u32(guest + 16, info.st_mode as u32);
    memory.write_u32(guest + 20, info.st_nlink as u32);
    memory.write_u32(guest + 24, info.st_uid);
    memory.write_u32(guest + 28, info.st_gid);
    memory.write_u64(guest + 32, info.st_rdev as u64);
    memory.write_u64(guest + 48, info.st_size as u64);
    memory.write_u32(guest + 56, info.st_blksize as u32);
    memory.write_u64(guest + 64, info.st_blocks as u64);
    memory.write_u32(guest + 72, info.st_atime as u32);
    memory.write_u32(guest + 76, info.st_atime_nsec as u32);
    memory.write_u32(guest + 80, info.st_mtime as u32);
    memory.write_u32(guest + 84, info.st_mtime_nsec as u32);
    memory.write_u32(guest + 88, info.st_ctime as u32);
    memory.write_u32(guest + 92, info.st_ctime_nsec as u32);
    memory.write_u64(guest + 96, info.st_ino as u64);
}

pub(super) fn poll_descriptors(uc: &Uc, fds: u32, count: u32, timeout: i32) -> Ret {
    // struct pollfd is the same 8 bytes on both sides.
    let fds = mem().host_or_null(fds) as usize;
    let (result, error) = without_gil(|| {
        let result = unsafe { libc::poll(fds as *mut libc::pollfd, count as libc::nfds_t, timeout) };
        (result, last_errno())
    });
    if result < 0 {
        set_errno(uc, error);
    }
    Ret::U32(result as u32)
}

pub(super) fn getcwd_into(uc: &Uc, buffer: u32, size: u32) -> Ret {
    match std::env::current_dir() {
        Ok(path) => {
            let text = path.as_os_str().as_encoded_bytes();
            let needed = text.len() as u32 + 1;
            if (buffer != 0 || size != 0) && needed > size {
                set_errno(uc, libc::ERANGE);
                return Ret::U32(0);
            }
            // getcwd(NULL, size) allocates the buffer (freed by the game with free).
            let target = if buffer == 0 {
                runtime::heap().malloc(size.max(needed))
            } else {
                buffer
            };
            if target == 0 {
                set_errno(uc, libc::ENOMEM);
                return Ret::U32(0);
            }
            mem().write_bytes(target, text);
            mem().write_u8(target + text.len() as u32, 0);
            Ret::U32(target)
        }
        Err(_) => {
            sync_errno(uc);
            Ret::U32(0)
        }
    }
}
