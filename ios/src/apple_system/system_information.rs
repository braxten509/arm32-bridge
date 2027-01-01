//! What the device and its system say about themselves: `sysctl`, `sysconf`, program and host names.
//!
//! Used by `super::register`, `super::extra`, `crate::iphone_32bit`, and the parts of `crate::apple`
//! that ask which device this is. Uses `super::phone_models`, `crate::loader::{symbols, varargs}` and
//! `crate::apple::services::paths`.
//!
//! Main parts, in order: the device model, `sysctl` by name and by number, `sysconf`, program and
//! host names, `register`, and unit tests.

use super::phone_models;
use crate::apple::core_data::system_version;
use crate::loader::symbols::{leak_cstr, Registry};
use crate::loader::{try_loaded, varargs};
use std::ffi::CStr;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The first iOS whose `sysctl` knows `kern.osproductversion`.
const FIRST_WITH_PRODUCT_VERSION: (isize, isize, isize) = (11, 3, 0);

pub fn device_model() -> String {
    phone_models::this_phone().machine.to_string()
}

pub fn sysctl_value(name: &str) -> Option<Vec<u8>> {
    let cpus = phone_models::processors() as i32;
    Some(match name {
        "hw.machine" => {
            let mut bytes = device_model().into_bytes();
            bytes.push(0);
            bytes
        }
        "hw.model" => [phone_models::this_phone().board.as_bytes(), b"\0"].concat(),
        "kern.osversion" => [system_version::build_version().as_bytes(), b"\0"].concat(),
        "kern.osrelease" => [system_version::darwin_release().as_bytes(), b"\0"].concat(),
        "kern.ostype" => b"Darwin\0".to_vec(),
        // A real iPhone has had this name since iOS 11.3; an app told an earlier one finds it unknown.
        "kern.osproductversion" if system_version::parsed_version() >= FIRST_WITH_PRODUCT_VERSION => {
            [system_version::version_string().as_bytes(), b"\0"].concat()
        }
        "kern.boottime" => boot_time().to_vec(),
        "kern.bootsessionuuid" => {
            let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
            [boot.trim().to_uppercase().as_bytes(), b"\0"].concat()
        }
        "hw.ncpu" | "hw.activecpu" | "hw.availcpu" | "hw.physicalcpu" | "hw.logicalcpu" | "hw.physicalcpu_max"
        | "hw.logicalcpu_max" => cpus.to_le_bytes().to_vec(),
        "hw.memsize" => phone_models::memory_bytes().to_le_bytes().to_vec(),
        "hw.physmem" | "hw.usermem" => phone_models::memory_bytes_32bit().to_le_bytes().to_vec(),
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

/// When the device was started, as a 64-bit `struct timeval` (seconds, then microseconds in the
/// low half of the second word). Worked out once, so that it never moves, as Apple's does not.
fn boot_time() -> [u8; 16] {
    static STARTED: OnceLock<[u8; 16]> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let mut awake: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut awake) };
        let running = Duration::new(awake.tv_sec as u64, awake.tv_nsec as u32);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let started = now.saturating_sub(running);
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&started.as_secs().to_le_bytes());
        bytes[8..12].copy_from_slice(&started.subsec_micros().to_le_bytes());
        bytes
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

/// The highest entry number of `sysctl_name`.
const LAST_ENTRY: i32 = 65;

/// The name of a numeric sysctl entry `sysctl_value` knows.
pub fn sysctl_name(parts: &[i32]) -> Option<&'static str> {
    match parts {
        [6, 1, ..] => Some("hw.machine"),
        [6, 2, ..] => Some("hw.model"),
        [6, 3, ..] => Some("hw.ncpu"),
        [6, 5, ..] => Some("hw.physmem"),
        [6, 7, ..] => Some("hw.pagesize"),
        [6, 16, ..] => Some("hw.cachelinesize"),
        [6, 17, ..] => Some("hw.l1icachesize"),
        [6, 18, ..] => Some("hw.l1dcachesize"),
        [6, 20, ..] => Some("hw.l2cachesize"),
        [6, 24, ..] => Some("hw.memsize"),
        [6, 25, ..] => Some("hw.availcpu"),
        [6, 15, ..] => Some("hw.cpufrequency"),
        [1, 1, ..] => Some("kern.ostype"),
        [1, 2, ..] => Some("kern.osrelease"),
        [1, 21, ..] => Some("kern.boottime"),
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

pub(crate) extern "C" fn ios_sysctl(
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

/// `sysctlnametomib`: the numbers of an entry, for the names that have fixed ones here.
unsafe extern "C" fn numbers_of_name(name: *const libc::c_char, out: *mut i32, count: *mut usize) -> i32 {
    let name = std::ffi::CStr::from_ptr(name).to_string_lossy();
    let mut groups = [1, 6]
        .into_iter()
        .flat_map(|group| (1..=LAST_ENTRY).map(move |entry| [group, entry]));
    let Some(parts) = groups.find(|parts| sysctl_name(parts) == Some(&*name)) else {
        super::set_host_errno(libc::ENOENT);
        return -1;
    };
    if *count < parts.len() {
        super::set_host_errno(libc::ENOMEM);
        return -1;
    }
    std::ptr::copy_nonoverlapping(parts.as_ptr(), out, parts.len());
    *count = parts.len();
    0
}

/// POSIX version reported by Darwin `<unistd.h>` (`_POSIX_VERSION` / `_POSIX2_VERSION`).
const DARWIN_POSIX_VERSION: i64 = 200_112;
const APPLE_PAGE_SIZE_BYTES: i64 = 16_384;

/// Full Darwin `<unistd.h>` `sysconf` table. Unsupported standard options return `-1` without
/// changing `errno`; unknown option numbers set `EINVAL` and return `-1`.
extern "C" fn ios_sysconf(name: i32) -> i64 {
    let cpus = phone_models::processors() as i64;
    match name {
        // _SC_ARG_MAX
        1 => 262_144,
        // _SC_CHILD_MAX
        2 => 266,
        // _SC_CLK_TCK
        3 => unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(100),
        // _SC_NGROUPS_MAX
        4 => 16,
        // _SC_OPEN_MAX, _SC_STREAM_MAX
        5 | 26 => unsafe { libc::sysconf(libc::_SC_OPEN_MAX) }.max(256),
        // _SC_JOB_CONTROL, _SC_SAVED_IDS
        6 | 7 => 1,
        // _SC_VERSION
        8 => DARWIN_POSIX_VERSION,
        // _SC_BC_BASE_MAX, _SC_BC_DIM_MAX, _SC_BC_SCALE_MAX, _SC_BC_STRING_MAX
        9 => 99,
        10 => 2048,
        11 => 99,
        12 => 1000,
        // _SC_COLL_WEIGHTS_MAX, _SC_EXPR_NEST_MAX, _SC_LINE_MAX, _SC_RE_DUP_MAX
        13 => 2,
        14 => 32,
        15 => 2048,
        16 => 255,
        // _SC_2_VERSION, _SC_2_C_BIND, _SC_2_C_DEV, _SC_2_CHAR_TERM, _SC_2_FORT_DEV,
        // _SC_2_FORT_RUN, _SC_2_LOCALEDEF, _SC_2_SW_DEV, _SC_2_UPE
        17..=20 | 22..=25 => DARWIN_POSIX_VERSION,
        21 => -1,
        // _SC_TZNAME_MAX
        27 => 255,
        // _SC_ASYNCHRONOUS_IO
        28 => DARWIN_POSIX_VERSION,
        // _SC_PAGESIZE / _SC_PAGE_SIZE
        29 => APPLE_PAGE_SIZE_BYTES,
        // _SC_MEMLOCK, _SC_MEMLOCK_RANGE, _SC_MEMORY_PROTECTION
        30 | 31 => -1,
        32 => DARWIN_POSIX_VERSION,
        // _SC_MESSAGE_PASSING, _SC_PRIORITIZED_IO, _SC_PRIORITY_SCHEDULING, _SC_REALTIME_SIGNALS
        33..=36 => -1,
        // _SC_SEMAPHORES
        37 => -1,
        // _SC_FSYNC, _SC_SHARED_MEMORY_OBJECTS
        38 | 39 => DARWIN_POSIX_VERSION,
        // _SC_SYNCHRONIZED_IO, _SC_TIMERS
        40 | 41 => -1,
        // _SC_AIO_LISTIO_MAX, _SC_AIO_MAX, _SC_AIO_PRIO_DELTA_MAX
        42 => 16,
        43 => 90,
        44 => 0,
        // _SC_DELAYTIMER_MAX, _SC_MQ_OPEN_MAX
        45 | 46 => -1,
        // _SC_MAPPED_FILES
        47 => DARWIN_POSIX_VERSION,
        // _SC_RTSIG_MAX, _SC_SEM_NSEMS_MAX
        48 | 49 => -1,
        // _SC_SEM_VALUE_MAX
        50 => 32_767,
        // _SC_SIGQUEUE_MAX, _SC_TIMER_MAX
        51 | 52 => -1,
        // _SC_IOV_MAX
        56 => 1024,
        // _SC_NPROCESSORS_CONF, _SC_NPROCESSORS_ONLN
        57 | 58 => cpus,
        // _SC_2_PBS .. _SC_2_PBS_TRACK, _SC_ADVISORY_INFO, _SC_BARRIERS, _SC_CLOCK_SELECTION, _SC_CPUTIME
        59..=68 => -1,
        // _SC_FILE_LOCKING
        69 => DARWIN_POSIX_VERSION,
        // _SC_GETGR_R_SIZE_MAX, _SC_GETPW_R_SIZE_MAX
        70 | 71 => 4096,
        // _SC_HOST_NAME_MAX, _SC_LOGIN_NAME_MAX
        72 | 73 => 255,
        // _SC_MONOTONIC_CLOCK
        74 => DARWIN_POSIX_VERSION,
        // _SC_MQ_PRIO_MAX
        75 => -1,
        // _SC_READER_WRITER_LOCKS, _SC_REGEXP
        76 | 77 => DARWIN_POSIX_VERSION,
        // _SC_SHELL
        78 => 1,
        // _SC_SPAWN
        79 => DARWIN_POSIX_VERSION,
        // _SC_SPIN_LOCKS, _SC_SPORADIC_SERVER
        80 | 81 => -1,
        // _SC_THREAD_ATTR_STACKADDR, _SC_THREAD_ATTR_STACKSIZE
        82 | 83 => DARWIN_POSIX_VERSION,
        // _SC_THREAD_CPUTIME
        84 => -1,
        // _SC_THREAD_DESTRUCTOR_ITERATIONS, _SC_THREAD_KEYS_MAX
        85 => 4,
        86 => 512,
        // _SC_THREAD_PRIO_INHERIT, _SC_THREAD_PRIO_PROTECT, _SC_THREAD_PRIORITY_SCHEDULING
        87..=89 => -1,
        // _SC_THREAD_PROCESS_SHARED, _SC_THREAD_SAFE_FUNCTIONS
        90 | 91 => DARWIN_POSIX_VERSION,
        // _SC_THREAD_SPORADIC_SERVER
        92 => -1,
        // _SC_THREAD_STACK_MIN
        93 => APPLE_PAGE_SIZE_BYTES,
        // _SC_THREAD_THREADS_MAX, _SC_TIMEOUTS
        94 | 95 => -1,
        // _SC_THREADS
        96 => DARWIN_POSIX_VERSION,
        // _SC_TRACE .. _SC_TRACE_LOG
        97..=100 => -1,
        // _SC_TTY_NAME_MAX
        101 => 128,
        // _SC_TYPED_MEMORY_OBJECTS
        102 => -1,
        // _SC_V6_ILP32_OFF32, _SC_V6_ILP32_OFFBIG, _SC_V6_LP64_OFF64, _SC_V6_LPBIG_OFFBIG
        103 | 104 => -1,
        105 | 106 => 1,
        // _SC_ATEXIT_MAX
        107 => i32::MAX as i64,
        // _SC_XOPEN_CRYPT, _SC_XOPEN_ENH_I18N
        108 | 109 => 1,
        // _SC_XOPEN_LEGACY, _SC_XOPEN_REALTIME, _SC_XOPEN_REALTIME_THREADS
        110..=112 => -1,
        // _SC_XOPEN_SHM
        113 => 1,
        // _SC_XOPEN_STREAMS
        114 => -1,
        // _SC_XOPEN_UNIX
        115 => 1,
        // _SC_XOPEN_VERSION
        116 => 600,
        // _SC_IPV6, _SC_RAW_SOCKETS
        118 | 119 => DARWIN_POSIX_VERSION,
        // _SC_SYMLOOP_MAX
        120 => 32,
        // _SC_XOPEN_XCU_VERSION
        121 => 4,
        // _SC_XBS5_ILP32_OFF32, _SC_XBS5_ILP32_OFFBIG, _SC_XBS5_LP64_OFF64, _SC_XBS5_LPBIG_OFFBIG
        122 | 123 => -1,
        124 | 125 => 1,
        // _SC_SS_REPL_MAX, _SC_TRACE_EVENT_NAME_MAX .. _SC_TRACE_USER_EVENT_MAX
        126..=130 => -1,
        // _SC_PASS_MAX
        131 => 128,
        // _SC_PHYS_PAGES
        200 => phone_models::memory_bytes() as i64 / APPLE_PAGE_SIZE_BYTES,
        _ => {
            crate::log!("sysconf {name}: not known");
            super::set_host_errno(libc::EINVAL);
            -1
        }
    }
}

/// The game's program file's own name.
pub fn program_name() -> String {
    try_loaded()
        .map(|loaded| loaded.path.rsplit('/').next().unwrap_or("game").to_string())
        .unwrap_or_else(|| "game".into())
}

extern "C" fn ios_getprogname() -> usize {
    static NAME: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *NAME.get_or_init(|| leak_cstr(&program_name()))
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

pub fn register(registry: &mut Registry) {
    registry.function("sysctlnametomib", numbers_of_name as usize);
    registry.function("sysctlbyname", ios_sysctlbyname as usize);
    registry.function("sysctl", ios_sysctl as usize);
    registry.function("sysconf", ios_sysconf as usize);
    registry.function("getprogname", ios_getprogname as usize);
    registry.function("_NSGetExecutablePath", ios_ns_get_executable_path as usize);
    registry.function("gethostname", ios_gethostname as usize);
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// An interface's link address entry: an if_msghdr (112 bytes) then a
    /// sockaddr_dl naming en0 with the address iOS gives apps (02:00:00:00:00:00).
    #[own_test]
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
