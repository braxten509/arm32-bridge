//! SystemConfiguration network reachability and BSD network interface stand-ins.
//!
//! Used by `crate::apple::register` to report offline network status and a single synthetic
//! Wi-Fi link interface (`en0`) with iOS 7's standard placeholder hardware address.
//! Uses `crate::loader::symbols` to register functions and allocate static C structures.
//!
//! Main parts, in order: link-address layout constants, `register`, reachability stubs,
//! and BSD `getifaddrs` / `freeifaddrs` / `link_ntoa` implementations.

use std::cell::RefCell;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, leak_cstr, Registry};

const REACHABILITY_WORDS: usize = 4;
const IFADDRS_WORDS: usize = 7;
const SOCKADDR_DL_BYTES: usize = 20;
const AF_LINK_FAMILY: u8 = 18;
pub(crate) const INTERFACE_INDEX: u16 = 1;
const ETHERNET_INTERFACE_TYPE: u8 = 6;
pub(crate) const INTERFACE_NAME: &str = "en0";
const INTERFACE_NAME_LENGTH: u8 = 3;
const HARDWARE_ADDRESS_LENGTH: u8 = 6;
const HARDWARE_ADDRESS: [u8; 6] = [2, 0, 0, 0, 0, 0];
const INTERFACE_FLAGS: u32 = 0x1 | 0x40;
const SOCKADDR_DATA_OFFSET: usize = 8;

/// Registers SystemConfiguration reachability and BSD interface query symbols.
pub fn register(registry: &mut Registry) {
    registry.function("SCNetworkReachabilityCreateWithName", reachability_create as usize);
    registry.function("SCNetworkReachabilityCreateWithAddress", reachability_create as usize);
    registry.function("SCNetworkReachabilityGetFlags", reachability_get_flags as usize);
    registry.function("SCNetworkReachabilitySetCallback", reachability_true_three as usize);
    registry.function(
        "SCNetworkReachabilityScheduleWithRunLoop",
        reachability_true_three as usize,
    );
    registry.function(
        "SCNetworkReachabilityUnscheduleFromRunLoop",
        reachability_true_three as usize,
    );
    registry.function("SCNetworkReachabilitySetDispatchQueue", reachability_true_two as usize);
    registry.function("CNCopySupportedInterfaces", copy_supported_interfaces as usize);
    registry.function("CNCopyCurrentNetworkInfo", copy_current_network_info as usize);
    registry.function("getifaddrs", getifaddrs as usize);
    registry.function("freeifaddrs", freeifaddrs as usize);
    registry.function("link_ntoa", link_ntoa as usize);
}

// ----- network reachability: always "not reachable" -----

extern "C" fn reachability_create(_allocator: usize, _target: usize) -> usize {
    leak([0usize; REACHABILITY_WORDS])
}

const REACHABILITY_FLAG_REACHABLE: u32 = 0x2;

extern "C" fn reachability_get_flags(_target: usize, flags: *mut u32) -> bool {
    if !flags.is_null() {
        let value = if gamebridge_offline::is_global_active() {
            REACHABILITY_FLAG_REACHABLE
        } else {
            0
        };
        unsafe { *flags = value };
    }
    true
}

extern "C" fn reachability_true_two(_first: usize, _second: usize) -> bool {
    true
}

extern "C" fn reachability_true_three(_first: usize, _second: usize, _third: usize) -> bool {
    true
}

/// Returns a retained array holding the single Wi-Fi interface name (`en0`).
extern "C" fn copy_supported_interfaces() -> Id {
    let name = string::make(INTERFACE_NAME);
    let interfaces = collections::array_from(&[name]);
    counted::release(name);
    interfaces
}

/// Returns `NULL`, matching iOS without Wi-Fi info entitlement or location permission.
extern "C" fn copy_current_network_info(_interface_name: Id) -> Id {
    0
}

/// Returns one Wi-Fi interface ("en0") carrying only a link hardware address.
///
/// Reports `02:00:00:00:00:00` like every iPhone since iOS 7. Uses Apple's
/// 56-byte `ifaddrs` layout and `sockaddr_dl` header format.
extern "C" fn getifaddrs(list: *mut usize) -> i32 {
    if list.is_null() {
        return -1;
    }
    let link = leak([0u8; SOCKADDR_DL_BYTES]) as *mut u8;
    let name = leak_cstr(INTERFACE_NAME);
    unsafe {
        *link = SOCKADDR_DL_BYTES as u8;
        *link.add(1) = AF_LINK_FAMILY;
        *(link.add(2) as *mut u16) = INTERFACE_INDEX;
        *link.add(4) = ETHERNET_INTERFACE_TYPE;
        *link.add(5) = INTERFACE_NAME_LENGTH;
        *link.add(6) = HARDWARE_ADDRESS_LENGTH;
        std::ptr::copy_nonoverlapping(
            INTERFACE_NAME.as_ptr(),
            link.add(SOCKADDR_DATA_OFFSET),
            INTERFACE_NAME_LENGTH as usize,
        );
        std::ptr::copy_nonoverlapping(
            HARDWARE_ADDRESS.as_ptr(),
            link.add(SOCKADDR_DATA_OFFSET + INTERFACE_NAME_LENGTH as usize),
            HARDWARE_ADDRESS_LENGTH as usize,
        );
        let entry = leak([0usize; IFADDRS_WORDS]) as *mut usize;
        *entry.add(1) = name;
        *(entry.add(2) as *mut u32) = INTERFACE_FLAGS;
        *entry.add(3) = link as usize;
        *list = entry as usize;
    }
    0
}

extern "C" fn freeifaddrs(_list: usize) {}

/// Formats a `sockaddr_dl` as `"en0:2.0.0.0.0.0"` (name and hex bytes).
extern "C" fn link_ntoa(address: *const u8) -> usize {
    thread_local! {
        static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }
    let text = unsafe {
        let name_length = *address.add(5) as usize;
        let address_length = *address.add(6) as usize;
        let data = address.add(SOCKADDR_DATA_OFFSET);
        let name = std::slice::from_raw_parts(data, name_length);
        let bytes = std::slice::from_raw_parts(data.add(name_length), address_length);
        let mut text = String::from_utf8_lossy(name).into_owned();
        if !bytes.is_empty() {
            text.push(':');
            text += &bytes
                .iter()
                .map(|byte| format!("{byte:x}"))
                .collect::<Vec<_>>()
                .join(".");
        }
        text
    };
    TEXT.with(|cell| {
        let mut buffer = cell.borrow_mut();
        *buffer = text.into_bytes();
        buffer.push(0);
        buffer.as_ptr() as usize
    })
}
