//! Apple file, memory-map, error-number, and system-information calls.
//!
//! Used by `super::register`, `super::libc`, `super::extra`, `super::net`, `crate::loader::cxx`,
//! `crate::fw`, and `crate::iphone_32bit`. Uses `arm32_bridge::ios32` for errno tables, `super::near`
//! and `super::threads`, `crate::loader::{output, symbols, varargs}`, and `crate::apple::services::paths`.
//!
//! Main parts, in order: `STDOUT_CELL`/`CellAddr`, Darwin errno translation, `open`/`openat`/`fcntl`,
//! `stat` and directory readers, path and `mmap` wrappers, `sysctl`/`sysconf` queries,
//! `register`, and unit tests.

use crate::loader::symbols::{leak, leak_cstr, Registry};
use crate::loader::{output, try_loaded, varargs};
use std::cell::Cell;
use std::ffi::CStr;

pub static STDOUT_CELL: CellAddr = CellAddr::new();

/// A fixed spot holding a pointer, filled at start-up.
pub struct CellAddr(std::sync::atomic::AtomicUsize);

impl Default for CellAddr {
    fn default() -> Self {
        Self::new()
    }
}

impl CellAddr {
    pub const fn new() -> Self {
        CellAddr(std::sync::atomic::AtomicUsize::new(0))
    }
    pub fn as_pointer(&self) -> *const usize {
        self.0.load(std::sync::atomic::Ordering::Relaxed) as *const usize
    }
}

// ----- errno -----

pub(crate) fn apple_errno(linux: i32) -> i32 {
    arm32_bridge::iphone_32bit::darwin_errno(linux)
}

thread_local! {
    static APPLE_ERRNO: Cell<i32> = const { Cell::new(0) };
}

/// Apple's errno cell. A host call that failed since the last look left a
/// non-zero host errno: translate it into the cell and clear the host value,
/// so values the game writes into the cell itself stay until the next error.
pub(crate) extern "C" fn error_location() -> *mut i32 {
    unsafe {
        let host = super::host_errno();
        let value = *host;
        APPLE_ERRNO.with(|cell| {
            if value != 0 {
                cell.set(apple_errno(value));
                *host = 0;
            }
            cell.as_ptr()
        })
    }
}

/// Sets Apple's errno to an Apple number that has no Linux twin (ENOATTR).
pub(crate) fn set_apple_errno(apple: i32) {
    unsafe { *super::host_errno() = 0 };
    APPLE_ERRNO.with(|cell| cell.set(apple));
}

/// The Linux number for an Apple errno (for the system's messages).
pub(crate) fn linux_errno(apple: i32) -> Option<i32> {
    arm32_bridge::iphone_32bit::linux_errno_from_darwin(apple)
}

// ----- open / fcntl -----

const APPLE_OPEN_NONBLOCK: i32 = 0x4;
const APPLE_OPEN_APPEND: i32 = 0x8;
pub(super) const APPLE_OPEN_WRITE_ONLY: i32 = 0x1;
pub(super) const APPLE_OPEN_CREATE: i32 = 0x200;
pub(super) const APPLE_OPEN_TRUNCATE: i32 = 0x400;
const APPLE_OPEN_EXCLUSIVE: i32 = 0x800;
const APPLE_OPEN_SHARED_LOCK: i32 = 0x10;
const APPLE_OPEN_EXCLUSIVE_LOCK: i32 = 0x20;
const APPLE_OPEN_ACCESS_MASK: i32 = 0x3;
/// `AT_FDCWD`: the directory number that means the current directory.
const APPLE_CURRENT_DIRECTORY: i32 = -2;

/// Apple's open flags whose only difference on Linux is their number.
const APPLE_OPEN_RENUMBERED: [(i32, i32); 6] = [
    (0x80, libc::O_SYNC),
    (0x100, libc::O_NOFOLLOW),
    (0x2_0000, libc::O_NOCTTY),
    (0x10_0000, libc::O_DIRECTORY),
    (0x40_0000, libc::O_DSYNC),
    (0x100_0000, libc::O_CLOEXEC),
];

fn open_flags(apple: i32) -> i32 {
    let mut flags = apple & 3;
    if apple & APPLE_OPEN_NONBLOCK != 0 {
        flags |= libc::O_NONBLOCK;
    }
    if apple & APPLE_OPEN_APPEND != 0 {
        flags |= libc::O_APPEND;
    }
    if apple & APPLE_OPEN_CREATE != 0 {
        flags |= libc::O_CREAT;
    }
    if apple & APPLE_OPEN_TRUNCATE != 0 {
        flags |= libc::O_TRUNC;
    }
    if apple & APPLE_OPEN_EXCLUSIVE != 0 {
        flags |= libc::O_EXCL;
    }
    for (apple_flag, host_flag) in APPLE_OPEN_RENUMBERED {
        if apple & apple_flag != 0 {
            flags |= host_flag;
        }
    }
    flags
}

fn apple_status_flags(linux: i32) -> i32 {
    let mut flags = linux & 3;
    if linux & libc::O_NONBLOCK != 0 {
        flags |= APPLE_OPEN_NONBLOCK;
    }
    if linux & libc::O_APPEND != 0 {
        flags |= APPLE_OPEN_APPEND;
    }
    flags
}

super::libc::variadic!(ios_open, 2, ios_open_impl);
super::libc::variadic!(ios_openat, 3, ios_openat_impl);
super::libc::variadic!(ios_fcntl, 2, ios_fcntl_impl);

#[no_mangle]
unsafe extern "C" fn ios_open_impl(path: *const libc::c_char, flags: i32, va: *const u64) -> i32 {
    open_in_directory(libc::AT_FDCWD, path, flags, va)
}

#[no_mangle]
unsafe extern "C" fn ios_openat_impl(
    directory: i32,
    path: *const libc::c_char,
    flags: i32,
    arguments: *const u64,
) -> i32 {
    open_in_directory(host_directory(directory), path, flags, arguments)
}

/// The host's number for the directory an Apple `...at` call starts from.
pub(super) fn host_directory(apple: i32) -> i32 {
    if apple == APPLE_CURRENT_DIRECTORY {
        libc::AT_FDCWD
    } else {
        // Linux's own "current directory" number is just a bad descriptor to Apple.
        apple.max(-1)
    }
}

/// `open` and `openat`: a relative `path` starts from `directory` (a host number).
/// `arguments` holds the mode, read only when the file may be created.
pub(super) unsafe fn open_in_directory(
    directory: i32,
    path: *const libc::c_char,
    flags: i32,
    arguments: *const u64,
) -> i32 {
    if path.is_null() {
        *super::host_errno() = libc::EFAULT;
        return -1;
    }
    if flags & APPLE_OPEN_ACCESS_MASK == APPLE_OPEN_ACCESS_MASK {
        *super::host_errno() = libc::EINVAL;
        return -1;
    }
    let mode = if flags & APPLE_OPEN_CREATE != 0 {
        *arguments as u32
    } else {
        0
    };
    let path = crate::apple::services::paths::host_path_c(path);
    let descriptor = super::threads::blocking(|| libc::openat(directory, path.as_ptr(), open_flags(flags), mode));
    if descriptor < 0 || flags & (APPLE_OPEN_SHARED_LOCK | APPLE_OPEN_EXCLUSIVE_LOCK) == 0 {
        return descriptor;
    }
    // Apple can lock the file as it opens it; Linux takes a second call.
    let mut lock = if flags & APPLE_OPEN_EXCLUSIVE_LOCK != 0 {
        libc::LOCK_EX
    } else {
        libc::LOCK_SH
    };
    if flags & APPLE_OPEN_NONBLOCK != 0 {
        lock |= libc::LOCK_NB;
    }
    if super::threads::blocking(|| libc::flock(descriptor, lock)) != 0 {
        let error = *super::host_errno();
        libc::close(descriptor);
        *super::host_errno() = error;
        return -1;
    }
    descriptor
}

#[no_mangle]
unsafe extern "C" fn ios_fcntl_impl(fd: i32, command: i32, va: *const u64) -> i32 {
    let arg = *va;
    match command {
        libc::F_GETFD | libc::F_SETFD | libc::F_DUPFD => libc::fcntl(fd, command, arg as i32),
        libc::F_GETFL => {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags < 0 {
                flags
            } else {
                apple_status_flags(flags)
            }
        }
        libc::F_SETFL => libc::fcntl(fd, libc::F_SETFL, open_flags(arg as i32 & !3)),
        // F_NOCACHE (48), F_RDAHEAD (45), F_FULLFSYNC (51): hints only.
        45 | 48 | 51 => 0,
        _ => {
            crate::log!("fcntl command {command} not translated, refusing");
            *super::host_errno() = libc::EINVAL;
            -1
        }
    }
}

// ----- stat -----

/// The size of Apple's `struct stat`.
pub(super) const APPLE_STAT_BYTES: usize = 144;

pub(super) unsafe fn apple_stat(host: &libc::stat, out: *mut u8) {
    std::ptr::write_bytes(out, 0, APPLE_STAT_BYTES);
    *(out as *mut i32) = host.st_dev as i32;
    *(out.add(4) as *mut u16) = host.st_mode as u16;
    *(out.add(6) as *mut u16) = host.st_nlink as u16;
    *(out.add(8) as *mut u64) = host.st_ino;
    *(out.add(16) as *mut u32) = super::user_accounts::apple_user_id(host.st_uid);
    *(out.add(20) as *mut u32) = super::user_accounts::apple_group_id(host.st_gid);
    *(out.add(24) as *mut i32) = host.st_rdev as i32;
    let times = [
        (host.st_atime, host.st_atime_nsec),
        (host.st_mtime, host.st_mtime_nsec),
        (host.st_ctime, host.st_ctime_nsec),
        (host.st_ctime, host.st_ctime_nsec),
    ];
    for (index, (seconds, nanos)) in times.iter().enumerate() {
        *(out.add(32 + index * 16) as *mut i64) = *seconds;
        *(out.add(40 + index * 16) as *mut i64) = *nanos;
    }
    *(out.add(96) as *mut i64) = host.st_size;
    *(out.add(104) as *mut i64) = host.st_blocks;
    *(out.add(112) as *mut i32) = host.st_blksize as i32;
}

extern "C" fn ios_stat(path: *const libc::c_char, out: *mut u8) -> i32 {
    unsafe {
        let path = crate::apple::services::paths::host_path_c(path);
        let mut host: libc::stat = std::mem::zeroed();
        let result = libc::stat(path.as_ptr(), &mut host);
        if result == 0 {
            apple_stat(&host, out);
        }
        result
    }
}

extern "C" fn ios_lstat(path: *const libc::c_char, out: *mut u8) -> i32 {
    unsafe {
        let path = crate::apple::services::paths::host_path_c(path);
        let mut host: libc::stat = std::mem::zeroed();
        let result = libc::lstat(path.as_ptr(), &mut host);
        if result == 0 {
            apple_stat(&host, out);
        }
        result
    }
}

extern "C" fn ios_fstat(fd: i32, out: *mut u8) -> i32 {
    unsafe {
        let mut host: libc::stat = std::mem::zeroed();
        let result = libc::fstat(fd, &mut host);
        if result == 0 {
            apple_stat(&host, out);
        }
        result
    }
}

// ----- directories (Apple dirent: ino 8, seekoff 8, reclen 2, namlen 2, type 1, name 1024) -----

thread_local! {
    static DIRENT: std::cell::RefCell<Box<[u8; 1048]>> = std::cell::RefCell::new(Box::new([0; 1048]));
}

extern "C" fn ios_opendir(path: *const libc::c_char) -> *mut libc::DIR {
    let path = unsafe { crate::apple::services::paths::host_path_c(path) };
    unsafe { libc::opendir(path.as_ptr()) }
}

extern "C" fn ios_readdir(directory: *mut libc::DIR) -> *mut u8 {
    unsafe {
        let entry = libc::readdir(directory);
        if entry.is_null() {
            return std::ptr::null_mut();
        }
        let name = CStr::from_ptr((*entry).d_name.as_ptr()).to_bytes();
        DIRENT.with(|cell| {
            let mut buffer = cell.borrow_mut();
            buffer.fill(0);
            let out = buffer.as_mut_ptr();
            *(out as *mut u64) = (*entry).d_ino;
            *(out.add(16) as *mut u16) = 1048;
            *(out.add(18) as *mut u16) = name.len().min(1023) as u16;
            *out.add(20) = (*entry).d_type;
            std::ptr::copy_nonoverlapping(name.as_ptr(), out.add(21), name.len().min(1023));
            out
        })
    }
}

// ----- other path calls go through the app-folder mapping -----

macro_rules! path_call {
    ($name:ident, $host:ident $(, $arg:ident : $ty:ty)*) => {
        extern "C" fn $name(path: *const libc::c_char $(, $arg: $ty)*) -> i32 {
            unsafe {
                let path = crate::apple::services::paths::host_path_c(path);
                libc::$host(path.as_ptr() $(, $arg)*)
            }
        }
    };
}

path_call!(ios_access, access, mode: i32);
path_call!(ios_chdir, chdir);
path_call!(ios_chmod, chmod, mode: libc::mode_t);
path_call!(ios_rmdir, rmdir);
path_call!(ios_unlink, unlink);
path_call!(ios_mkdir, mkdir, mode: libc::mode_t);

extern "C" fn ios_rename(from: *const libc::c_char, to: *const libc::c_char) -> i32 {
    unsafe {
        let from = crate::apple::services::paths::host_path_c(from);
        let to = crate::apple::services::paths::host_path_c(to);
        libc::rename(from.as_ptr(), to.as_ptr())
    }
}

pub(crate) extern "C" fn ios_fopen(path: *const libc::c_char, mode: *const libc::c_char) -> *mut libc::FILE {
    unsafe {
        let path = crate::apple::services::paths::host_path_c(path);
        libc::fopen(path.as_ptr(), mode)
    }
}

extern "C" fn ios_utimes(path: *const libc::c_char, times: *const libc::timeval) -> i32 {
    unsafe {
        let path = crate::apple::services::paths::host_path_c(path);
        libc::utimes(path.as_ptr(), times)
    }
}

extern "C" fn ios_mkstemp(template: *mut libc::c_char) -> i32 {
    unsafe { libc::mkstemp(template) }
}

// ----- mmap -----

pub(crate) extern "C" fn ios_mmap(
    address: usize,
    length: usize,
    protection: i32,
    apple_flags: i32,
    fd: i32,
    offset: i64,
) -> usize {
    let mut flags = apple_flags & (libc::MAP_SHARED | libc::MAP_PRIVATE | libc::MAP_FIXED);
    if apple_flags & 0x1000 != 0 {
        flags |= libc::MAP_ANONYMOUS;
    }
    let protection = protection & (libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC);
    // Plain memory goes in the near stretch, with the game's malloc blocks.
    if flags & (libc::MAP_ANONYMOUS | libc::MAP_FIXED) == libc::MAP_ANONYMOUS && flags & libc::MAP_SHARED == 0 {
        if let Some(address) = super::near::map(length, protection, 0) {
            return address;
        }
    }
    unsafe {
        libc::mmap(
            address as *mut _,
            length,
            protection,
            flags,
            if flags & libc::MAP_ANONYMOUS != 0 { -1 } else { fd },
            offset,
        ) as usize
    }
}

pub(crate) extern "C" fn ios_munmap(address: usize, length: usize) -> i32 {
    if super::near::unmap(address, length) {
        return 0;
    }
    unsafe { libc::munmap(address as *mut _, length) }
}

// ----- system information -----

pub fn device_model() -> String {
    std::env::var("IOS_DEVICE").unwrap_or_else(|_| "iPhone6,1".into())
}

pub fn sysctl_value(name: &str) -> Option<Vec<u8>> {
    let cpus = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }.clamp(1, 2) as i32;
    Some(match name {
        "hw.machine" => {
            let mut bytes = device_model().into_bytes();
            bytes.push(0);
            bytes
        }
        "hw.model" => b"N51AP\0".to_vec(),
        "kern.osversion" => b"12D508\0".to_vec(),
        "kern.osrelease" => b"14.0.0\0".to_vec(),
        "kern.ostype" => b"Darwin\0".to_vec(),
        "hw.ncpu" | "hw.activecpu" | "hw.physicalcpu" | "hw.logicalcpu" => cpus.to_le_bytes().to_vec(),
        "hw.memsize" => (1u64 << 30).to_le_bytes().to_vec(),
        "hw.physmem" | "hw.usermem" => (1u32 << 30).to_le_bytes().to_vec(),
        "hw.pagesize" => 16384i32.to_le_bytes().to_vec(),
        "hw.cpufrequency" | "hw.cpufrequency_max" => 1_300_000_000u64.to_le_bytes().to_vec(),
        "hw.busfrequency" => 100_000_000u64.to_le_bytes().to_vec(),
        "hw.cachelinesize" => 64i32.to_le_bytes().to_vec(),
        "hw.l1dcachesize" | "hw.l1icachesize" => 65536i32.to_le_bytes().to_vec(),
        "hw.l2cachesize" => (1i32 << 20).to_le_bytes().to_vec(),
        "hw.cputype" => 0x0100_000Ci32.to_le_bytes().to_vec(),
        "hw.cpusubtype" => 0i32.to_le_bytes().to_vec(),
        _ => return None,
    })
}

unsafe fn answer(value: &[u8], old: *mut u8, old_length: *mut usize) -> i32 {
    if old_length.is_null() {
        return 0;
    }
    if old.is_null() {
        *old_length = value.len();
        return 0;
    }
    if *old_length < value.len() {
        *super::host_errno() = libc::ENOMEM;
        return -1;
    }
    std::ptr::copy_nonoverlapping(value.as_ptr(), old, value.len());
    *old_length = value.len();
    0
}

extern "C" fn ios_sysctlbyname(
    name: *const libc::c_char,
    old: *mut u8,
    old_length: *mut usize,
    _new: usize,
    _new_length: usize,
) -> i32 {
    let name = unsafe { CStr::from_ptr(name).to_string_lossy().into_owned() };
    match sysctl_value(&name) {
        Some(value) => unsafe { answer(&value, old, old_length) },
        None => {
            crate::log!("sysctl {name}: not known, answered 'no such entry'");
            unsafe { *super::host_errno() = libc::ENOENT };
            -1
        }
    }
}

/// The name of a numeric sysctl entry `sysctl_value` knows.
pub fn sysctl_name(parts: &[i32]) -> Option<&'static str> {
    match parts {
        [6, 1, ..] => Some("hw.machine"),
        [6, 2, ..] => Some("hw.model"),
        [6, 3, ..] => Some("hw.ncpu"),
        [6, 5, ..] => Some("hw.physmem"),
        [6, 7, ..] => Some("hw.pagesize"),
        [6, 24, ..] => Some("hw.memsize"),
        [6, 15, ..] => Some("hw.cpufrequency"),
        [1, 65, ..] => Some("kern.osversion"),
        _ => None,
    }
}

/// A numeric entry whose answer depends on the numbers: an interface's
/// link-level address (CTL_NET, PF_ROUTE, 0, AF_LINK, NET_RT_IFLIST,
/// index), as games read the "MAC address".
pub fn sysctl_numeric(parts: &[i32]) -> Option<Vec<u8>> {
    let [4, 17, 0, 18, 3, index] = *parts else { return None };
    // struct if_msghdr (the same on armv7 and arm64): length, version 5,
    // RTM_IFINFO, addresses RTA_IFP, flags up/broadcast/running/multicast, index.
    let mut entry = vec![0u8; 112];
    entry[2] = 5;
    entry[3] = 0xe;
    entry[4..8].copy_from_slice(&0x10i32.to_le_bytes());
    entry[8..12].copy_from_slice(&0x8863i32.to_le_bytes());
    entry[12..14].copy_from_slice(&(index as u16).to_le_bytes());
    // struct sockaddr_dl: length 20, AF_LINK, index, IFT_ETHER, "en0" then the
    // address iOS has given apps since iOS 7.
    let mut link = vec![20, 18];
    link.extend((index as u16).to_le_bytes());
    link.extend([6, 3, 6, 0]);
    link.extend(b"en0");
    link.extend([2, 0, 0, 0, 0, 0]);
    link.extend([0; 3]);
    entry.extend(link);
    let length = entry.len() as u16;
    entry[0..2].copy_from_slice(&length.to_le_bytes());
    Some(entry)
}

extern "C" fn ios_sysctl(
    mib: *const i32,
    count: u32,
    old: *mut u8,
    old_length: *mut usize,
    _new: usize,
    _new_length: usize,
) -> i32 {
    let parts: Vec<i32> = (0..count as usize).map(|i| unsafe { *mib.add(i) }).collect();
    if let Some(name) = sysctl_name(&parts) {
        return unsafe { answer(&sysctl_value(name).unwrap(), old, old_length) };
    }
    if let Some(value) = sysctl_numeric(&parts) {
        return unsafe { answer(&value, old, old_length) };
    }
    if let [1, 14, ..] = parts.as_slice() {
        // Process information (used to check for a debugger): all zero = not traced.
        return unsafe { answer(&[0u8; 648], old, old_length) };
    }
    crate::log!("sysctl {parts:?}: not known, answered 'no such entry'");
    unsafe { *super::host_errno() = libc::ENOENT };
    -1
}

extern "C" fn ios_sysconf(name: i32) -> i64 {
    let host = match name {
        3 => libc::_SC_CLK_TCK,
        5 => libc::_SC_OPEN_MAX,
        29 => return 16384,
        57 => libc::_SC_NPROCESSORS_CONF,
        58 => libc::_SC_NPROCESSORS_ONLN,
        200 => return (1i64 << 30) / 16384,
        _ => {
            crate::log!("sysconf {name}: not known");
            return -1;
        }
    };
    unsafe { libc::sysconf(host) }
}

extern "C" fn ios_getprogname() -> usize {
    static NAME: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *NAME.get_or_init(|| {
        let name = try_loaded()
            .map(|loaded| loaded.path.rsplit('/').next().unwrap_or("game").to_string())
            .unwrap_or_else(|| "game".into());
        leak_cstr(&name)
    })
}

extern "C" fn ios_ns_get_executable_path(buffer: *mut libc::c_char, size: *mut u32) -> i32 {
    let path = crate::apple::services::paths::apple_executable_path();
    let bytes = path.as_bytes();
    unsafe {
        if (*size as usize) < bytes.len() + 1 {
            *size = bytes.len() as u32 + 1;
            return -1;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer as *mut u8, bytes.len());
        *buffer.add(bytes.len()) = 0;
    }
    0
}

extern "C" fn ios_gethostname(name: *mut libc::c_char, length: usize) -> i32 {
    unsafe { varargs::write_bounded(name, length, b"iPhone") };
    0
}

extern "C" fn ios_close(descriptor: i32) -> i32 {
    gamebridge_offline::socket_http::close_offline_socket(descriptor);
    unsafe { libc::close(descriptor) }
}

pub fn register(registry: &mut Registry) {
    // Duplicate fd 0 per registry (matching stdout/stderr) so repeated `register` calls do not trip
    // Android fdsan and a guest `fclose(stdin)` cannot invalidate a cached stream for later runs.
    let stdin = {
        let duplicate = unsafe { libc::dup(0) };
        if duplicate < 0 {
            0
        } else {
            let file = unsafe { libc::fdopen(duplicate, c"r".as_ptr()) };
            if file.is_null() {
                unsafe { libc::close(duplicate) };
                0
            } else {
                file as usize
            }
        }
    };
    let stdout = output::game_file(1) as usize;
    let stderr = output::game_file(2) as usize;
    let stdout_cell = leak(stdout);
    STDOUT_CELL.0.store(stdout_cell, std::sync::atomic::Ordering::Relaxed);
    registry.data("__stdinp", leak(stdin));
    registry.data("__stdoutp", stdout_cell);
    registry.data("__stderrp", leak(stderr));
    registry.function("__error", error_location as usize);
    registry.function("open", ios_open as usize);
    registry.function("openat", ios_openat as usize);
    registry.function("fcntl", ios_fcntl as usize);
    registry.function("stat", ios_stat as usize);
    registry.function("lstat", ios_lstat as usize);
    registry.function("fstat", ios_fstat as usize);
    registry.function("opendir", ios_opendir as usize);
    // opendir with options (hide whiteouts, drop doubled names) that change nothing here: the
    // host lists each name once. The extra argument is left unread.
    registry.function("__opendir2", ios_opendir as usize);
    registry.function("readdir", ios_readdir as usize);
    registry.function("closedir", libc::closedir as usize);
    registry.function("access", ios_access as usize);
    registry.function("chdir", ios_chdir as usize);
    registry.function("chmod", ios_chmod as usize);
    registry.function("rmdir", ios_rmdir as usize);
    registry.function("unlink", ios_unlink as usize);
    registry.function("mkdir", ios_mkdir as usize);
    registry.function("rename", ios_rename as usize);
    registry.function("fopen", ios_fopen as usize);
    registry.function("utimes", ios_utimes as usize);
    registry.function("mkstemp", ios_mkstemp as usize);
    registry.function("mmap", ios_mmap as usize);
    registry.function("munmap", ios_munmap as usize);
    registry.function("mprotect", libc::mprotect as usize);
    registry.function("close", ios_close as usize);
    registry.function("lseek", libc::lseek as usize);
    registry.function("fflush", libc::fflush as usize);
    registry.function("fwrite", libc::fwrite as usize);
    registry.function("fread", libc::fread as usize);
    registry.function("fclose", libc::fclose as usize);
    registry.function("fgets", libc::fgets as usize);
    registry.function("fseek", libc::fseek as usize);
    registry.function("ftell", libc::ftell as usize);
    registry.function("fputs", libc::fputs as usize);
    registry.function("gettimeofday", libc::gettimeofday as usize);
    registry.function("sysctlbyname", ios_sysctlbyname as usize);
    registry.function("sysctl", ios_sysctl as usize);
    registry.function("sysconf", ios_sysconf as usize);
    registry.function("getprogname", ios_getprogname as usize);
    registry.function("_NSGetExecutablePath", ios_ns_get_executable_path as usize);
    registry.function("gethostname", ios_gethostname as usize);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An interface's link address entry: an if_msghdr (112 bytes) then a
    /// sockaddr_dl naming en0 with the address iOS gives apps (02:00:00:00:00:00).
    #[test]
    fn the_link_address_entry_reads_like_darwins() {
        let entry = sysctl_numeric(&[4, 17, 0, 18, 3, 2]).expect("an answer");
        assert_eq!(u16::from_le_bytes([entry[0], entry[1]]) as usize, entry.len());
        assert_eq!(&entry[12..14], &2u16.to_le_bytes(), "the interface's index");
        let link = &entry[112..];
        assert_eq!(
            (link[1], link[5], link[6]),
            (18, 3, 6),
            "AF_LINK, name and address lengths"
        );
        assert_eq!(&link[8..11], b"en0");
        assert_eq!(&link[11..17], &[2, 0, 0, 0, 0, 0]);
        assert!(sysctl_numeric(&[4, 17, 0, 18, 1, 2]).is_none());
    }
}
