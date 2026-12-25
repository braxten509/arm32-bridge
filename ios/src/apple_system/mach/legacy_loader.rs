//! Older questions about the program's files.
//!
//! Sections and segments by name, and the first dynamic loader calls (`NSLookupAndBindSymbol`).
//!
//! Used by `super::register`. Uses `super::{dynamic_loader, loaded_images}`, `crate::loader::
//! {images, linked_sdk, symbols}`, and `crate::apple_system::program_arguments`.
//!
//! Main parts, in order: `register`, sections and segments of the program itself, versions, and
//! names looked up the old way.

use libc::c_char;

use super::dynamic_loader::{find_symbol, gamebridge_dlopen_from};
use super::loaded_images::{find_segment, get_section_data_unslid, get_section_record};
use crate::apple_system::program_arguments;
use crate::loader::symbols::Registry;
use crate::loader::{images, linked_sdk};

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "getsectbyname": own_section, "getsectdata": own_section_data, "getsegbyname": own_segment,
        "getsegmentdata": segment_data, "dyld_get_program_sdk_version": sdk_version,
        "dyld_get_program_min_os_version": oldest_system, "dlopen_preflight": can_open,
        "NSIsSymbolNameDefined": is_defined, "NSLookupAndBindSymbol": look_up, "NSAddressOfSymbol": same_address,
        "NSLookupSymbolInImage": look_up_in, "NSVersionOfRunTimeLibrary": unknown_version, "_dyld_present": yes,
        "_dyld_all_twolevel_modules_prebound": yes, "_NSGetProgname": program_name, "__cxa_finalize": run_at_exit,
    );
}

extern "C" fn yes() -> i32 {
    1
}

/// -1: the program does not use that library.
extern "C" fn unknown_version() -> i32 {
    -1
}

fn program() -> usize {
    images::image_at(0).map_or(0, |file| file.start)
}

// ----- Sections and segments -----

extern "C" fn own_section(segment: *const u8, section: *const u8) -> usize {
    get_section_record(program(), segment, section)
}

extern "C" fn own_section_data(segment: *const u8, section: *const u8, size: *mut u64) -> usize {
    get_section_data_unslid(program(), segment, section, size)
}

unsafe extern "C" fn own_segment(name: *const u8) -> usize {
    find_segment(program(), name).map_or(0, |segment| segment.record)
}

/// `getsegmentdata`: where the segment is in memory, and its size.
unsafe extern "C" fn segment_data(header: usize, name: *const u8, size: *mut u64) -> usize {
    let Some(segment) = find_segment(header, name) else {
        return 0;
    };
    if !size.is_null() {
        *size = segment.size;
    }
    segment.address.wrapping_add(segment.slide) as usize
}

// ----- Versions, as 0xMMMMmmpp -----

extern "C" fn sdk_version() -> u32 {
    linked_sdk::program_versions().1
}

extern "C" fn oldest_system() -> u32 {
    linked_sdk::program_versions().0
}

// ----- Names -----

extern "C" fn can_open(path: *const c_char) -> bool {
    const LAZY: i32 = 1;
    !path.is_null() && gamebridge_dlopen_from(path, LAZY, 0) != 0
}

/// The address of a linker name such as `_malloc`.
unsafe fn address_of(name: *const c_char) -> Option<usize> {
    let name = std::ffi::CStr::from_ptr(name).to_str().ok()?;
    find_symbol(None, name.strip_prefix('_')?)
}

unsafe extern "C" fn is_defined(name: *const c_char) -> i32 {
    i32::from(address_of(name).is_some())
}

/// An `NSSymbol` here is simply the address it stands for.
unsafe extern "C" fn look_up(name: *const c_char) -> usize {
    address_of(name).unwrap_or(0)
}

unsafe extern "C" fn look_up_in(_image: usize, name: *const c_char, _options: u32) -> usize {
    look_up(name)
}

extern "C" fn same_address(symbol: usize) -> usize {
    symbol
}

extern "C" fn program_name() -> usize {
    program_arguments::name_cell()
}

/// `__cxa_finalize`: a file's own at-exit functions. All of them (null) run when the game ends.
unsafe extern "C" fn run_at_exit(file: usize) {
    extern "C" {
        fn __cxa_finalize(file: usize);
    }
    if file != 0 {
        __cxa_finalize(file);
    }
}
