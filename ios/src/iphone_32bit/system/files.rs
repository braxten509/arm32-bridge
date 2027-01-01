//! Darwin 32-bit file status, filesystem stats, 64-bit offsets, `open`, `ioctl`, `poll`, and xattrs.
//!
//! Used by `super::register`, `crate::iphone_32bit::net` (`host_open_flags`, `apple_status_flags`),
//! and `crate::iphone_32bit::darwin_abi_tests`. Uses `arm32_bridge::{android::system_calls,
//! engine::{apple_error_numbers, runtime}}` and host `libc`.
//!
//! Main parts, in order: Darwin layout and flag constants, public `STAT_SIZE`/`write_stat` and
//! flag-conversion helpers, `register`, and private `stat`/`statfs`/`statvfs` writers.

use crate::apple::services::paths;
use crate::apple_system::file_calls::{make_pipe, make_pipe_inside};
use arm32_bridge::android::system_calls::HostFile;
use arm32_bridge::engine::apple_error_numbers::darwin_errno;
use arm32_bridge::engine::runtime::{self, mem, shared, ArgSource, Ret, Uc};
use arm32_bridge::handler;

use super::super::function;
use super::{checked, checked64, host_cstring, host_errno};

/// Size of Darwin armv7's `struct stat` (64-bit inode layout; `long long` is 4-byte aligned).
pub const STAT_SIZE: u32 = 108;

const STATFS_SIZE: usize = 2168;
const DARWIN_FIONREAD: u32 = 0x4004_667F;
const DARWIN_FIONBIO: u32 = 0x8004_667E;
const DARWIN_POLLWRBAND: i16 = 0x100;
const DARWIN_ENOATTR: u32 = 93;
const DARWIN_OPEN_WRITE_FLAGS: u32 = 0x3 | 0x8 | 0x200 | 0x400;
const HFS_TYPE: u32 = 0x11;
const HFS_JOURNALED_SUBTYPE: u32 = 1;
const MNT_RDONLY: u32 = 0x1;
const MNT_NOSUID: u32 = 0x8;
const MNT_LOCAL: u32 = 0x1000;
const MNT_JOURNALED: u32 = 0x80_0000;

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

/// Writes a host `struct stat` into guest memory using Darwin armv7's 64-bit-inode layout.
///
/// Field offsets: `dev` 0, `mode` 4 (`u16`), `nlink` 6 (`u16`), `ino` 8 (`u64`), `uid` 16,
/// `gid` 20, `rdev` 24, `atime` 28, `mtime` 36, `ctime` 44, `birthtime` 52, `size` 60 (`u64`),
/// `blocks` 68 (`u64`), `blksize` 76, `flags` 80, `gen` 84, `lspare` 88, `qspare` 92..108.
pub fn write_stat(guest: u32, file_stat: &libc::stat) {
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(guest), 0, STAT_SIZE as usize) };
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

/// Translates Darwin `open()` flags into the host OS flag bits.
pub(crate) fn host_open_flags(darwin: u32) -> i32 {
    let mut host = (darwin & 3) as i32;
    for (apple, linux) in DARWIN_OPEN_FLAGS {
        if darwin & apple != 0 {
            host |= linux;
        }
    }
    host
}

/// Translates host `open()`/`fcntl()` status flags into Darwin bits, dropping unknown host bits.
pub(crate) fn apple_status_flags(linux: i32) -> u32 {
    let mut apple = (linux & 3) as u32;
    for (host, darwin) in HOST_STATUS_FLAGS {
        if linux & host != 0 {
            apple |= darwin;
        }
    }
    apple
}

/// Registers Darwin errno, stat, filesystem-stat, descriptor I/O, `ioctl`, `poll`, and xattr calls.
pub(super) fn register() {
    function(
        "__error",
        handler!(|uc, args| Ret::U32(uc.get_data().errno_slot)).unwrap(),
    );
    function(
        "stat",
        handler!(|uc, args| {
            let (path, out) = (args.u32(), args.u32());
            let mapped = unsafe { paths::host_zone_read_path_bytes(host_cstring(path)) };
            let mut file_stat: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::stat(mapped.as_ptr(), &mut file_stat) };
            stat_into(uc, result, &file_stat, out)
        })
        .unwrap(),
    );
    function(
        "lstat",
        handler!(|uc, args| {
            let (path, out) = (args.u32(), args.u32());
            let mapped = unsafe { paths::host_zone_read_path_bytes(host_cstring(path)) };
            let mut file_stat: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::lstat(mapped.as_ptr(), &mut file_stat) };
            stat_into(uc, result, &file_stat, out)
        })
        .unwrap(),
    );
    function(
        "fstat",
        handler!(|uc, args| {
            let (descriptor, out) = (args.i32(), args.u32());
            let mut file_stat: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::fstat(descriptor, &mut file_stat) };
            stat_into(uc, result, &file_stat, out)
        })
        .unwrap(),
    );
    // statfs/statvfs(path, out), fstatfs/fstatvfs(descriptor, out).
    for name in ["statfs", "statvfs", "fstatfs", "fstatvfs"] {
        function(
            name,
            handler!(|uc, args| {
                let name = uc.get_data().current_call;
                let (target, out) = (args.u32(), args.u32());
                let mut host: libc::statvfs = unsafe { std::mem::zeroed() };
                let result = if name.starts_with('f') {
                    unsafe { libc::fstatvfs(target as i32, &mut host) }
                } else {
                    unsafe { libc::statvfs(host_cstring(target), &mut host) }
                };
                file_system_into(uc, result, &host, out, name.ends_with("vfs"))
            })
            .unwrap(),
        );
    }
    function(
        "open",
        handler!(|uc, args| {
            let (path, flags, mode) = (args.u32(), args.u32(), args.u32());
            let result = if flags & DARWIN_OPEN_WRITE_FLAGS == 0 {
                let mapped = unsafe { paths::host_zone_read_path_bytes(host_cstring(path)) };
                unsafe { libc::open(mapped.as_ptr(), host_open_flags(flags), mode) }
            } else {
                unsafe { libc::open(host_cstring(path), host_open_flags(flags), mode) }
            };
            checked(uc, result as i64)
        })
        .unwrap(),
    );
    function(
        "mkfifo",
        handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.u32());
            checked(uc, unsafe { make_pipe(host_cstring(path), mode) } as i64)
        })
        .unwrap(),
    );
    function(
        "mkfifoat",
        handler!(|uc, args| {
            let (directory, path, mode) = (args.i32(), args.u32(), args.u32());
            checked(uc, unsafe { make_pipe_inside(directory, host_cstring(path), mode) }
                as i64)
        })
        .unwrap(),
    );
    // off_t is 64 bits on Darwin: lseek(int, off_t, int) -> off_t.
    function(
        "lseek",
        handler!(|uc, args| {
            let (descriptor, offset, whence) = (args.i32(), args.i64(), args.i32());
            checked64(uc, unsafe { libc::lseek(descriptor, offset, whence) })
        })
        .unwrap(),
    );
    function(
        "ftruncate",
        handler!(|uc, args| {
            let (descriptor, length) = (args.i32(), args.i64());
            checked(uc, unsafe { libc::ftruncate(descriptor, length) } as i64)
        })
        .unwrap(),
    );
    function(
        "pread",
        handler!(|uc, args| {
            let (descriptor, buffer, length, offset) = (args.i32(), args.u32(), args.u32(), args.i64());
            checked(
                uc,
                unsafe { libc::pread(descriptor, mem().host(buffer).cast(), length as usize, offset) } as i64,
            )
        })
        .unwrap(),
    );
    function(
        "pwrite",
        handler!(|uc, args| {
            let (descriptor, buffer, length, offset) = (args.i32(), args.u32(), args.u32(), args.i64());
            checked(
                uc,
                unsafe { libc::pwrite(descriptor, mem().host(buffer).cast(), length as usize, offset) } as i64,
            )
        })
        .unwrap(),
    );
    function(
        "fseeko",
        handler!(|uc, args| {
            let (file, offset, whence) = (args.u32(), args.i64(), args.i32());
            match shared().state.files.get(&file).copied() {
                Some(HostFile::Stream(stream)) => {
                    checked(uc, unsafe { libc::fseeko(stream as *mut libc::FILE, offset, whence) }
                        as i64)
                }
                _ => Ret::U32(u32::MAX),
            }
        })
        .unwrap(),
    );
    function(
        "ftello",
        handler!(|uc, args| {
            let file = args.u32();
            match shared().state.files.get(&file).copied() {
                Some(HostFile::Stream(stream)) => checked64(uc, unsafe { libc::ftello(stream as *mut libc::FILE) }),
                _ => Ret::U64(u64::MAX),
            }
        })
        .unwrap(),
    );
    // ioctl(descriptor, request, argument): Darwin request numbers for matching descriptor calls.
    function(
        "ioctl",
        handler!(|uc, args| {
            let (descriptor, request, argument) = (args.i32(), args.u32(), args.u32());
            let host = match request {
                DARWIN_FIONREAD => libc::FIONREAD,
                DARWIN_FIONBIO => libc::FIONBIO,
                _ => {
                    mem().write_u32(uc.get_data().errno_slot, darwin_errno(libc::ENOTTY) as u32);
                    return Ret::U32(u32::MAX);
                }
            };
            checked(uc, unsafe { libc::ioctl(descriptor, host as _, mem().host(argument)) }
                as i64)
        })
        .unwrap(),
    );
    // poll(list, count, timeout): struct pollfd is 8 bytes on both; POLLWRBAND and POLLWRNORM differ.
    function(
        "poll",
        handler!(|uc, args| {
            let (list, count, timeout) = (args.u32(), args.u32(), args.i32());
            let mut descriptors: Vec<libc::pollfd> = (0..count)
                .map(|i| {
                    let events = mem().read_u16(list + i * 8 + 4) as i16;
                    libc::pollfd {
                        fd: mem().read_u32(list + i * 8) as i32,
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
                let result =
                    unsafe { libc::poll(descriptors.as_mut_ptr(), descriptors.len() as libc::nfds_t, timeout) };
                (result, host_errno(), descriptors)
            });
            if result < 0 {
                mem().write_u32(uc.get_data().errno_slot, darwin_errno(errno) as u32);
            }
            for (i, descriptor) in descriptors.iter().enumerate() {
                let host = descriptor.revents;
                let darwin = (host & !(libc::POLLWRNORM | libc::POLLWRBAND))
                    | if host & libc::POLLWRNORM != 0 { libc::POLLOUT } else { 0 }
                    | if host & libc::POLLWRBAND != 0 {
                        DARWIN_POLLWRBAND
                    } else {
                        0
                    };
                mem().write_u16(list + i as u32 * 8 + 6, darwin as u16);
            }
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    // Backup flags (com.apple.MobileBackup) and other extended attributes: accepted, not kept.
    function("setxattr", handler!(|uc, args| Ret::U32(0)).unwrap());
    function("removexattr", handler!(|uc, args| Ret::U32(0)).unwrap());
    function(
        "getxattr",
        handler!(|uc, args| {
            mem().write_u32(uc.get_data().errno_slot, DARWIN_ENOATTR);
            Ret::U32(u32::MAX)
        })
        .unwrap(),
    );
    function(
        "chmod",
        handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.u32());
            checked(uc, unsafe { libc::chmod(host_cstring(path), mode) } as i64)
        })
        .unwrap(),
    );
    function(
        "utimes",
        handler!(|uc, args| {
            let (path, times) = (args.u32(), args.u32());
            let pair = (times != 0).then(|| {
                let memory = mem();
                [
                    libc::timeval {
                        tv_sec: memory.read_u32(times) as i32 as libc::time_t,
                        tv_usec: memory.read_u32(times + 4) as i32 as libc::suseconds_t,
                    },
                    libc::timeval {
                        tv_sec: memory.read_u32(times + 8) as i32 as libc::time_t,
                        tv_usec: memory.read_u32(times + 12) as i32 as libc::suseconds_t,
                    },
                ]
            });
            let pointer = pair.as_ref().map_or(std::ptr::null(), |values| values.as_ptr());
            checked(uc, unsafe { libc::utimes(host_cstring(path), pointer) } as i64)
        })
        .unwrap(),
    );
    function(
        "flock",
        handler!(|uc, args| {
            let (descriptor, operation) = (args.i32(), args.i32());
            let (result, errno) = runtime::without_gil(|| {
                let result = unsafe { libc::flock(descriptor, operation) };
                (result, host_errno())
            });
            if result < 0 {
                mem().write_u32(uc.get_data().errno_slot, darwin_errno(errno) as u32);
            }
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    function(
        "fsync",
        handler!(|uc, args| {
            let descriptor = args.i32();
            checked(uc, unsafe { libc::fsync(descriptor) } as i64)
        })
        .unwrap(),
    );
}

fn stat_into(uc: &Uc, result: i32, file_stat: &libc::stat, out: u32) -> Ret {
    if result == 0 {
        write_stat(out, file_stat);
    }
    checked(uc, result as i64)
}

/// Writes host filesystem sizes in Darwin's `statfs` or `statvfs` layout for `/private/var`.
fn file_system_into(uc: &Uc, result: i32, host: &libc::statvfs, out: u32, darwin_statvfs: bool) -> Ret {
    if result != 0 {
        return checked(uc, result as i64);
    }
    let memory = mem();
    if darwin_statvfs {
        // 32-bit counts: scale the fragment size up until block counts fit in u32.
        let (mut fragment, mut counts) = (
            host.f_frsize as u64,
            [host.f_blocks as u64, host.f_bfree as u64, host.f_bavail as u64],
        );
        while counts.iter().any(|&count| count > u32::MAX as u64) {
            fragment *= 2;
            counts = counts.map(|count| count / 2);
        }
        let words = [
            host.f_bsize as u32,
            fragment as u32,
            counts[0] as u32,
            counts[1] as u32,
            counts[2] as u32,
            host.f_files.min(u32::MAX as u64) as u32,
            host.f_ffree.min(u32::MAX as u64) as u32,
            host.f_favail.min(u32::MAX as u64) as u32,
            host.f_fsid as u32,
            (host.f_flag & (libc::ST_RDONLY | libc::ST_NOSUID)) as u32,
            host.f_namemax as u32,
        ];
        for (i, word) in words.iter().enumerate() {
            memory.write_u32(out + i as u32 * 4, *word);
        }
        return Ret::U32(0);
    }
    // struct statfs: f_bsize, f_iosize, then 64-bit blocks/bfree/bavail/files/ffree.
    memory.write_bytes(out, &[0; STATFS_SIZE]);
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
    Ret::U32(0)
}
