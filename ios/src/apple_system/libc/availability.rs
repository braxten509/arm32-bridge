//! The iOS version C code asks for.
//!
//! `_availability_version_check` stands behind `@available(iOS ...)`;
//! `os_system_version_get_current_version` tells the whole version.
//!
//! Used by `super::register`. Uses `crate::apple::screens::views` (the iOS version the rest
//! of the layer reports) and `crate::loader::symbols`.
//!
//! Each entry names a platform and the oldest version wanted, as `major.minor.patch` packed
//! into 16, 8 and 8 bits. Only iOS entries can be met here.
//!
//! Main parts, in order: constants and the entry layout, `register`, the two answers, and packing.

use crate::loader::symbols::Registry;

/// `PLATFORM_IOS` in Apple's Mach-O build versions.
const PLATFORM_IOS: u32 = 2;
const MAJOR_SHIFT: u32 = 16;
const MINOR_SHIFT: u32 = 8;
const PART_MASK: u32 = 0xFF;

#[repr(C)]
struct BuildVersion {
    platform: u32,
    version: u32,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("_availability_version_check", version_check as usize);
    registry.function("os_system_version_get_current_version", current_version as usize);
}

/// Whether the reported system is at least as new as an iOS entry asks.
unsafe extern "C" fn version_check(count: u32, versions: *const BuildVersion) -> bool {
    if count == 0 || versions.is_null() {
        return false;
    }
    let system = packed(crate::apple::core_data::system_version::reported_system_version());
    std::slice::from_raw_parts(versions, count as usize)
        .iter()
        .any(|wanted| wanted.platform == PLATFORM_IOS && system >= wanted.version)
}

/// Fills `struct os_system_version_s`: major, minor and patch. Gives 0 for success.
unsafe extern "C" fn current_version(answer: *mut [u32; 3]) -> i32 {
    if answer.is_null() {
        return -1;
    }
    let version = packed(crate::apple::core_data::system_version::reported_system_version());
    answer.write([
        version >> MAJOR_SHIFT,
        version >> MINOR_SHIFT & PART_MASK,
        version & PART_MASK,
    ]);
    0
}

/// "8.2" as `0x0008_0200`.
fn packed(version: &str) -> u32 {
    let mut parts = version.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    (major << MAJOR_SHIFT) | (minor << MINOR_SHIFT) | patch
}
