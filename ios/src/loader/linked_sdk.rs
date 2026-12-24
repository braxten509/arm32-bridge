//! Which iOS SDK the loaded 64-bit game was built with.
//!
//! Some Apple functions keep their old behaviour for programs built before a given iOS version,
//! so a stand-in asks here. Used by `crate::apple::core_data::crypto`. Uses `super::load`.
//!
//! The answer is read from the game's own Mach-O header, which is loaded at the start of its
//! memory.
//!
//! Main parts, in order: the load command layout, the public question, and reading the header.

/// The load commands that name the SDK, and where in them it is.
const LC_VERSION_MIN_IPHONEOS: u32 = 0x25;
const LC_BUILD_VERSION: u32 = 0x32;
const VERSION_MIN_SDK_OFFSET: usize = 12;
const BUILD_VERSION_SDK_OFFSET: usize = 16;
/// The 64-bit Mach-O header: its size, and where it counts its load commands.
const HEADER_BYTES: usize = 32;
const COMMAND_COUNT_OFFSET: usize = 16;
/// Versions are packed as major (16 bits), minor, and patch.
const MAJOR_VERSION_SHIFT: u32 = 16;

/// Whether the game was built with the SDK of iOS `major` or later; yes when it does not say.
pub fn built_with_sdk_at_least(major: u32) -> bool {
    let Some(loaded) = super::try_loaded() else {
        return true;
    };
    unsafe { sdk_of(loaded.start as *const u8) }.is_none_or(|version| version >> MAJOR_VERSION_SHIFT >= major)
}

unsafe fn sdk_of(header: *const u8) -> Option<u32> {
    let word = |offset: usize| unsafe { (header.add(offset) as *const u32).read_unaligned() };
    let mut command = HEADER_BYTES;
    for _ in 0..word(COMMAND_COUNT_OFFSET) {
        match word(command) {
            LC_VERSION_MIN_IPHONEOS => return Some(word(command + VERSION_MIN_SDK_OFFSET)),
            LC_BUILD_VERSION => return Some(word(command + BUILD_VERSION_SDK_OFFSET)),
            _ => command += word(command + 4) as usize,
        }
    }
    None
}
