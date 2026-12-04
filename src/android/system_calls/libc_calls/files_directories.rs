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

use super::{checked, host_text, last_errno, set_errno, sync_errno};
use crate::engine::memory::GuestMem;
use crate::engine::runtime::{self, mem, shared, without_gil, ArgSource, Handler, Ret};
use crate::handler;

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
            checked(uc, open_guest_path(path, flags, 0) as i64)
        }),
        "open" => handler!(|uc, args| {
            let (path, flags, mode) = (args.u32(), args.u32(), args.u32());
            checked(uc, open_guest_path(path, flags, mode) as i64)
        }),
        // The _chk forms add a buffer size after the same arguments.
        "read" | "__read_chk" => handler!(|uc, args| {
            let (fd, buffer, length) = (args.i32(), args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::read(fd, mem().host(buffer).cast(), length as usize) } as i64,
            )
        }),
        "write" | "__write_chk" => handler!(|uc, args| {
            let (fd, buffer, length) = (args.i32(), args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::write(fd, mem().host(buffer).cast(), length as usize) } as i64,
            )
        }),
        "writev" => handler!(|uc, args| {
            // struct iovec is { pointer, length }: 8 bytes here, 16 on the phone.
            let (fd, vector, count) = (args.i32(), args.u32(), args.i32());
            let parts: Vec<libc::iovec> = (0..count.max(0) as u32)
                .map(|i| libc::iovec {
                    iov_base: mem().host_or_null(mem().read_u32(vector + i * 8)).cast(),
                    iov_len: mem().read_u32(vector + i * 8 + 4) as usize,
                })
                .collect();
            checked(uc, unsafe { libc::writev(fd, parts.as_ptr(), parts.len() as i32) }
                as i64)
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
        "truncate" => handler!(|uc, args| {
            let (path, length) = (args.u32(), args.i32());
            checked(uc, unsafe { libc::truncate(host_text(path), length as libc::off_t) }
                as i64)
        }),
        "fsync" => handler!(|uc, args| checked(uc, unsafe { libc::fsync(args.i32()) } as i64)),
        "rmdir" => handler!(|uc, args| checked(uc, unsafe { libc::rmdir(host_text(args.u32())) } as i64)),
        "access" => handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.i32());
            checked(uc, unsafe { libc::access(host_text(path), mode) } as i64)
        }),
        "mkdir" => handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.u32());
            checked(uc, unsafe { libc::mkdir(host_text(path), mode as libc::mode_t) } as i64)
        }),
        "chdir" => handler!(|uc, args| checked(uc, unsafe { libc::chdir(host_text(args.u32())) } as i64)),
        "chmod" => handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.u32());
            checked(uc, unsafe { libc::chmod(host_text(path), mode as libc::mode_t) } as i64)
        }),
        "unlink" => handler!(|uc, args| checked(uc, unsafe { libc::unlink(host_text(args.u32())) } as i64)),
        "remove" => handler!(|uc, args| checked(uc, unsafe { libc::remove(host_text(args.u32())) } as i64)),
        "rename" => handler!(|uc, args| {
            let (from, to) = (args.u32(), args.u32());
            checked(uc, unsafe { libc::rename(host_text(from), host_text(to)) } as i64)
        }),
        "umask" => handler!(|uc, args| Ret::U32(unsafe { libc::umask(args.u32() as libc::mode_t) } as u32)),
        "mkstemp" => handler!(|uc, args| checked(uc, unsafe { libc::mkstemp(host_text(args.u32())) } as i64)),
        "statfs" => handler!(|uc, args| {
            let (path, out) = (args.u32(), args.u32());
            let mut info: libc::statfs = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::statfs(host_text(path), &mut info) };
            if result == 0 {
                // bionic ARM32 struct statfs: u32 type and block size, five u64 counts, then
                // fsid (2 x i32), name length, fragment size, flags and 4 spare words (84 bytes). Flags
                // stay 0: not every host libc reports them in statfs.
                let memory = mem();
                memory.write_bytes(out, &[0; 84]);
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
            }
            checked(uc, result as i64)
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
            checked(uc, unsafe { libc::utime(host_text(path), pointer) } as i64)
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
            checked(uc, unsafe { libc::utimes(host_text(path), pointer) } as i64)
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
            // Games use bionic's _PC_ numbers (0-19), the same as the phone's own; glibc (the PC
            // tool) numbers them differently.
            #[cfg(target_os = "android")]
            let host = (name < 20).then_some(name as i32);
            #[cfg(not(target_os = "android"))]
            let host = [13, 0, 1, 2, 3, 4, 5, 20, 18, 14, 15, 16, 17, 19, 6, 7, 8, 10, 11, 9]
                .get(name as usize)
                .copied();
            let Some(host) = host else {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            };
            // long is 32 bits here.
            let value = unsafe { libc::pathconf(host_text(path), host) };
            checked(
                uc,
                value.clamp(i32::MIN as libc::c_long, i32::MAX as libc::c_long) as i64,
            )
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
        "stat" | "lstat" => handler!(|uc, args| {
            let (path, out) = (args.u32(), args.u32());
            let mut info: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::stat(host_text(path), &mut info) };
            if result == 0 {
                write_stat32(mem(), out, &info);
            }
            checked(uc, result as i64)
        }),
        "fstat" => handler!(|uc, args| {
            let (fd, out) = (args.i32(), args.u32());
            let mut info: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::fstat(fd, &mut info) };
            if result == 0 {
                write_stat32(mem(), out, &info);
            }
            checked(uc, result as i64)
        }),
        "fcntl" => handler!(|uc, args| {
            let (fd, command, argument) = (args.i32(), args.i32(), args.u32());
            if (0..=4).contains(&command) {
                checked(uc, unsafe { libc::fcntl(fd, command, argument as libc::c_int) } as i64)
            } else {
                set_errno(uc, libc::EINVAL);
                Ret::U32(u32::MAX)
            }
        }),
        "dup" => handler!(|uc, args| checked(uc, unsafe { libc::dup(args.i32()) } as i64)),
        "dup2" => handler!(|uc, args| {
            let (from, to) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::dup2(from, to) } as i64)
        }),
        "pipe" => handler!(|uc, args| {
            let out = args.u32();
            let mut fds = [0i32; 2];
            let result = unsafe { libc::pipe(fds.as_mut_ptr()) };
            mem().write_u32(out, fds[0] as u32);
            mem().write_u32(out + 4, fds[1] as u32);
            checked(uc, result as i64)
        }),
        "poll" => handler!(|uc, args| {
            // struct pollfd is the same 8 bytes on both sides.
            let (fds, count, timeout) = (args.u32(), args.u32(), args.i32());
            let fds = mem().host(fds) as usize;
            let (result, error) = without_gil(|| {
                let result = unsafe { libc::poll(fds as *mut libc::pollfd, count as libc::nfds_t, timeout) };
                (result, last_errno())
            });
            if result < 0 {
                set_errno(uc, error);
            }
            Ret::U32(result as u32)
        }),
        "readlink" => handler!(|uc, args| {
            let (path, buffer, size) = (args.u32(), args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::readlink(host_text(path), host_text(buffer), size as usize) } as i64,
            )
        }),
        "isatty" => handler!(|uc, args| Ret::U32((unsafe { libc::isatty(args.i32()) } == 1) as u32)),
        "getcwd" => handler!(|uc, args| {
            let (buffer, size) = (args.u32(), args.u32());
            match std::env::current_dir() {
                Ok(path) => {
                    let text = path.to_string_lossy().into_owned();
                    let needed = text.len() as u32 + 1;
                    if (buffer != 0 || size != 0) && needed > size {
                        set_errno(uc, libc::ERANGE);
                        return Ret::U32(0);
                    }
                    // getcwd(NULL, size) allocates the buffer (freed by the game with free).
                    let buffer = if buffer == 0 {
                        runtime::heap().malloc(size.max(needed))
                    } else {
                        buffer
                    };
                    mem().write_bytes(buffer, text.as_bytes());
                    mem().write_u8(buffer + text.len() as u32, 0);
                    Ret::U32(buffer)
                }
                Err(_) => {
                    sync_errno(uc);
                    Ret::U32(0)
                }
            }
        }),
        "opendir" => handler!(|uc, args| {
            let path = args.u32();
            let directory = unsafe { libc::opendir(host_text(path)) };
            if directory.is_null() {
                sync_errno(uc);
                return Ret::U32(0);
            }
            // The guest handle doubles as the buffer readdir() fills.
            let handle = runtime::heap().calloc(1, 280);
            shared().state.directories.insert(handle, (directory as usize, handle));
            Ret::U32(handle)
        }),
        "readdir" => handler!(|uc, args| {
            let handle = args.u32();
            let Some(&(directory, buffer)) = shared().state.directories.get(&handle) else {
                return Ret::U32(0);
            };
            let entry = unsafe { libc::readdir(directory as *mut libc::DIR) };
            if entry.is_null() {
                return Ret::U32(0);
            }
            write_dirent(buffer, unsafe { &*entry });
            Ret::U32(buffer)
        }),
        // readdir_r(directory, entry, result): fills the caller's entry; *result is it, or null at the end.
        "readdir_r" => handler!(|uc, args| {
            let (handle, out, result) = (args.u32(), args.u32(), args.u32());
            let Some(&(directory, _)) = shared().state.directories.get(&handle) else {
                return Ret::U32(libc::EBADF as u32);
            };
            let entry = unsafe { libc::readdir(directory as *mut libc::DIR) };
            if entry.is_null() {
                mem().write_u32(result, 0);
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
                    unsafe { libc::closedir(directory as *mut libc::DIR) };
                    runtime::heap().free(handle);
                    Ret::U32(0)
                }
                None => Ret::U32(u32::MAX),
            }
        }),
        _ => None,
    }
}

/// ARM32 open() flag bits that differ from the host's numbering.
fn host_open_flags(flags: u32) -> i32 {
    const ARM_DIRECTORY: u32 = 0o40000;
    const ARM_NOFOLLOW: u32 = 0o100000;
    const ARM_DIRECT: u32 = 0o200000;
    const ARM_LARGEFILE: u32 = 0o400000;
    let mut host = (flags & !(ARM_DIRECTORY | ARM_NOFOLLOW | ARM_DIRECT | ARM_LARGEFILE)) as i32;
    if flags & ARM_DIRECTORY != 0 {
        host |= libc::O_DIRECTORY;
    }
    if flags & ARM_NOFOLLOW != 0 {
        host |= libc::O_NOFOLLOW;
    }
    if flags & ARM_DIRECT != 0 {
        host |= libc::O_DIRECT;
    }
    host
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

fn open_guest_path(path: u32, flags: u32, mode: u32) -> i32 {
    if let Some(fd) = emulated_cpu_file(path) {
        return fd;
    }
    unsafe { libc::open(host_text(path), host_open_flags(flags), mode) }
}

/// Writes a host directory entry as a bionic ARM32 dirent: u64 d_ino, i64 d_off, u16 d_reclen,
/// u8 d_type, char d_name[256].
fn write_dirent(buffer: u32, entry: &libc::dirent) {
    let memory = mem();
    memory.write_u64(buffer, entry.d_ino as u64);
    memory.write_u64(buffer + 8, entry.d_off as u64);
    memory.write_u16(buffer + 16, 280);
    memory.write_u8(buffer + 18, entry.d_type);
    let name = unsafe { std::ffi::CStr::from_ptr(entry.d_name.as_ptr()) }.to_bytes();
    let length = name.len().min(255);
    memory.write_bytes(buffer + 19, &name[..length]);
    memory.write_u8(buffer + 19 + length as u32, 0);
}

/// Writes a host `struct stat` as bionic ARM32's 104-byte `struct stat`.
fn write_stat32(memory: GuestMem, guest: u32, info: &libc::stat) {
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
