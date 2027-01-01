//! Which iOS SDK the running game was built with.
//!
//! Some Apple functions keep their old behaviour for programs built before a given iOS version,
//! so a stand-in asks here. Used by `crate::apple::core_data::crypto` and `crate::apple_system::mach`. Uses `super::load`
//! and `core_data::system_version`.
//!
//! The answer is read from the game's own Mach-O header, which is loaded at the start of its
//! memory.
//!
//! Main parts, in order: the load command layout, the public question, and reading the header.

use crate::apple::core_data::system_version::sdk_of_app;

/// The load commands that name the SDK, and where in them it is. The oldest system comes just before.
const LC_VERSION_MIN_IPHONEOS: u32 = 0x25;
const LC_BUILD_VERSION: u32 = 0x32;
const VERSION_MIN_SDK_OFFSET: usize = 12;
const BUILD_VERSION_SDK_OFFSET: usize = 16;
/// The 64-bit Mach-O header: its size, and where it counts its load commands.
const HEADER_BYTES: usize = 32;
const COMMAND_COUNT_OFFSET: usize = 16;
/// Versions are packed as major (16 bits), minor, and patch.
const MAJOR_VERSION_SHIFT: u32 = 16;

/// Whether the game was built with the SDK of iOS `major` or later; yes when nothing says.
///
/// A 32-bit game is not loaded the way a 64-bit one is, so its `Info.plist` answers for it.
pub fn built_with_sdk_at_least(major: u32) -> bool {
    super::try_loaded()
        .and_then(|loaded| unsafe { versions_of(loaded.start as *const u8) })
        .map(|(_, sdk)| sdk >> MAJOR_VERSION_SHIFT)
        .or_else(sdk_of_app)
        .is_none_or(|sdk| sdk >= major)
}

/// The oldest iOS the game runs on, and the SDK it was built with; zeros when it does not say.
pub fn program_versions() -> (u32, u32) {
    super::try_loaded()
        .and_then(|loaded| unsafe { versions_of(loaded.start as *const u8) })
        .unwrap_or_default()
}

/// Major iOS SDK version recorded in the loaded Mach-O binary, if present.
pub fn program_sdk_major() -> Option<u32> {
    let major = program_versions().1 >> MAJOR_VERSION_SHIFT;
    (major > 0).then_some(major)
}

unsafe fn versions_of(header: *const u8) -> Option<(u32, u32)> {
    let word = |offset: usize| unsafe { (header.add(offset) as *const u32).read_unaligned() };
    let mut command = HEADER_BYTES;
    for _ in 0..word(COMMAND_COUNT_OFFSET) {
        match word(command) {
            LC_VERSION_MIN_IPHONEOS => {
                return Some((
                    word(command + VERSION_MIN_SDK_OFFSET - 4),
                    word(command + VERSION_MIN_SDK_OFFSET),
                ))
            }
            LC_BUILD_VERSION => {
                return Some((
                    word(command + BUILD_VERSION_SDK_OFFSET - 4),
                    word(command + BUILD_VERSION_SDK_OFFSET),
                ))
            }
            _ => command += word(command + 4) as usize,
        }
    }
    None
}
