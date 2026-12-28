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

extern "C" fn ios_sysconf(name: i32) -> i64 {
    let host = match name {
        3 => libc::_SC_CLK_TCK,
        5 => libc::_SC_OPEN_MAX,
        29 => return 16384,
        57 => libc::_SC_NPROCESSORS_CONF,
        58 => libc::_SC_NPROCESSORS_ONLN,
        200 => return phone_models::memory_bytes() as i64 / 16384,
        _ => {
            crate::log!("sysconf {name}: not known");
            return -1;
        }
    };
    unsafe { libc::sysconf(host) }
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
