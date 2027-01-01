//! Questions about the loaded files: `_dyld_*`, `getsect*`, and per-thread variables.
//!
//! Used by `super::register`. Uses `crate::loader::images` and
//! `crate::loader::thread_variables` (`_tlv_bootstrap`, `_tlv_atexit`); the `getsect*`
//! calls read the Mach-O header in memory that the caller passes, as Apple's do.
//!
//! Main parts, in order: Mach-O header layout, `register`, the dyld image queries, and
//! the section lookups.
//!
//! The image list holds the game's own files (Apple's libraries are not files here).
//! Nothing is ever unloaded, so "image removed" callbacks are never called.

use crate::loader::images;
use crate::loader::symbols::Registry;
use crate::loader::thread_variables;

const HEADER_BYTES: usize = 32;
const COMMAND_COUNT_OFFSET: usize = 16;
const FILE_TYPE_OFFSET: usize = 12;
const OBJECT_FILE: u32 = 1;
const SEGMENT_COMMAND: u32 = 0x19;
const SEGMENT_NAME_OFFSET: usize = 8;
const SEGMENT_ADDRESS_OFFSET: usize = 24;
const SEGMENT_SIZE_OFFSET: usize = 32;
const SEGMENT_SECTION_COUNT_OFFSET: usize = 64;
const SEGMENT_BYTES: usize = 72;
const SECTION_BYTES: usize = 80;
const SECTION_SEGMENT_NAME_OFFSET: usize = 16;
const SECTION_ADDRESS_OFFSET: usize = 32;
const SECTION_SIZE_OFFSET: usize = 40;
const NAME_BYTES: usize = 16;

/// A section or segment found in a header.
pub(super) struct Found {
    /// Its `section_64` or `segment_command_64` record.
    pub(super) record: usize,
    pub(super) address: u64,
    pub(super) size: u64,
    /// How far the file was moved from where it was linked.
    pub(super) slide: u64,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("_dyld_image_count", dyld_image_count as usize);
    registry.function("_dyld_get_image_header", dyld_get_image_header as usize);
    registry.function("_dyld_get_image_name", dyld_get_image_name as usize);
    registry.function("_dyld_get_image_vmaddr_slide", dyld_get_image_vmaddr_slide as usize);
    registry.function("_dyld_register_func_for_add_image", dyld_register_add_image as usize);
    registry.function(
        "_dyld_register_func_for_remove_image",
        dyld_register_remove_image as usize,
    );
    registry.function("_dyld_is_objc_constant", dyld_is_constant_object as usize);
    registry.function("_NSGetMachExecuteHeader", get_execute_header as usize);
    registry.function("getsectbynamefromheader", get_section_record as usize);
    registry.function("getsectbynamefromheader_64", get_section_record as usize);
    registry.function("getsectdatafromheader", get_section_data_narrow as usize);
    registry.function("getsectdatafromheader_64", get_section_data_unslid as usize);
    registry.function("getsectiondata", get_section_data as usize);
    registry.function("get_etext", get_text_end as usize);
    registry.function("get_edata", get_data_end as usize);
    registry.function("get_end", get_program_end as usize);
    registry.function("_tlv_bootstrap", thread_variables::entry_point());
    registry.function("_tlv_atexit", thread_variables::thread_variable_at_exit as usize);
}

extern "C" fn dyld_image_count() -> u32 {
    images::image_count() as u32
}

/// Whether an object is one of the constants in Apple's own library file. We have no such file.
extern "C" fn dyld_is_constant_object(_kind: u32, _object: usize) -> bool {
    false
}

extern "C" fn dyld_get_image_header(index: u32) -> usize {
    images::image_at(index as usize).map_or(0, |file| file.start)
}

extern "C" fn dyld_get_image_name(index: u32) -> usize {
    images::image_at(index as usize).map_or(0, |file| file.path_address)
}

extern "C" fn dyld_get_image_vmaddr_slide(index: u32) -> isize {
    images::image_at(index as usize).map_or(0, |file| file.slide as isize)
}

extern "C" fn dyld_register_add_image(callback: usize) {
    images::register_add_callback(callback);
}

extern "C" fn dyld_register_remove_image(_callback: usize) {}

extern "C" fn get_execute_header() -> usize {
    images::image_at(0).map_or(0, |file| file.start)
}

/// `get_etext`: first address after the main executable's `__TEXT` segment.
extern "C" fn get_text_end() -> usize {
    let header = get_execute_header();
    unsafe { find_segment(header, c"__TEXT".as_ptr().cast()) }.map_or(0, |found| {
        found.address.wrapping_add(found.size).wrapping_add(found.slide) as usize
    })
}

/// `get_edata`: first address after the main executable's `__DATA` segment.
extern "C" fn get_data_end() -> usize {
    let header = get_execute_header();
    unsafe { find_segment(header, c"__DATA".as_ptr().cast()) }.map_or_else(
        || get_text_end(),
        |found| found.address.wrapping_add(found.size).wrapping_add(found.slide) as usize,
    )
}

/// `get_end`: first address after the last non-`__LINKEDIT` segment of the main executable.
extern "C" fn get_program_end() -> usize {
    let header = get_execute_header();
    if header == 0 {
        return 0;
    }
    unsafe {
        let word = |at: usize| (at as *const u32).read_unaligned();
        let long = |at: usize| (at as *const u64).read_unaligned();
        let matches = |at: usize, wanted: *const u8| libc::strncmp(at as *const _, wanted.cast(), NAME_BYTES) == 0;
        let mut slide = 0u64;
        let mut highest = 0u64;
        let mut command = header + HEADER_BYTES;
        for _ in 0..word(header + COMMAND_COUNT_OFFSET) {
            if word(command) == SEGMENT_COMMAND {
                let name_at = command + SEGMENT_NAME_OFFSET;
                let address = long(command + SEGMENT_ADDRESS_OFFSET);
                let size = long(command + SEGMENT_SIZE_OFFSET);
                if matches(name_at, c"__TEXT".as_ptr().cast()) {
                    slide = (header as u64).wrapping_sub(address);
                }
                if !matches(name_at, c"__LINKEDIT".as_ptr().cast()) && !matches(name_at, c"__PAGEZERO".as_ptr().cast())
                {
                    highest = highest.max(address.wrapping_add(size));
                }
            }
            command += word(command + 4) as usize;
        }
        if highest == 0 {
            0
        } else {
            highest.wrapping_add(slide) as usize
        }
    }
}

/// getsectbynamefromheader(_64): the section's own record in the header, or null.
pub(super) extern "C" fn get_section_record(header: usize, segment: *const u8, section: *const u8) -> usize {
    unsafe { find_section(header, segment, section) }.map_or(0, |found| found.record)
}

/// getsectdatafromheader: as the `_64` one, but the size it writes is 32 bits wide.
extern "C" fn get_section_data_narrow(header: usize, segment: *const u8, section: *const u8, size: *mut u32) -> usize {
    let mut wide = 0;
    let address = get_section_data_unslid(header, segment, section, &mut wide);
    if !size.is_null() {
        unsafe { size.write_unaligned(wide as u32) };
    }
    address
}

/// getsectdatafromheader_64: the address as linked (not moved), and the size.
pub(super) extern "C" fn get_section_data_unslid(
    header: usize,
    segment: *const u8,
    section: *const u8,
    size: *mut u64,
) -> usize {
    let found = unsafe { find_section(header, segment, section) };
    if !size.is_null() {
        unsafe { size.write_unaligned(found.as_ref().map_or(0, |found| found.size)) };
    }
    found.map_or(0, |found| found.address as usize)
}

/// getsectiondata: where the section is in memory; `size` is left alone when not found.
extern "C" fn get_section_data(header: usize, segment: *const u8, section: *const u8, size: *mut u64) -> usize {
    let Some(found) = (unsafe { find_section(header, segment, section) }) else {
        return 0;
    };
    if !size.is_null() {
        unsafe { size.write_unaligned(found.size) };
    }
    found.address.wrapping_add(found.slide) as usize
}

/// The segment with this name in a 64-bit header in memory.
pub(super) unsafe fn find_segment(header: usize, name: *const u8) -> Option<Found> {
    if header == 0 || name.is_null() {
        return None;
    }
    let word = |at: usize| (at as *const u32).read_unaligned();
    let long = |at: usize| (at as *const u64).read_unaligned();
    let matches = |at: usize, wanted: *const u8| libc::strncmp(at as *const _, wanted.cast(), NAME_BYTES) == 0;
    let mut found = None;
    let mut slide = 0;
    let mut command = header + HEADER_BYTES;
    for _ in 0..word(header + COMMAND_COUNT_OFFSET) {
        if word(command) == SEGMENT_COMMAND {
            if matches(command + SEGMENT_NAME_OFFSET, c"__TEXT".as_ptr().cast()) {
                slide = (header as u64).wrapping_sub(long(command + SEGMENT_ADDRESS_OFFSET));
            }
            if found.is_none() && matches(command + SEGMENT_NAME_OFFSET, name) {
                found = Some(command);
            }
        }
        command += word(command + 4) as usize;
    }
    found.map(|record| Found {
        record,
        address: long(record + SEGMENT_ADDRESS_OFFSET),
        size: long(record + SEGMENT_SIZE_OFFSET),
        slide,
    })
}

/// Looks through the load commands after a 64-bit header in memory.
unsafe fn find_section(header: usize, segment: *const u8, section: *const u8) -> Option<Found> {
    if header == 0 || segment.is_null() || section.is_null() {
        return None;
    }
    let word = |at: usize| (at as *const u32).read_unaligned();
    let long = |at: usize| (at as *const u64).read_unaligned();
    let matches = |at: usize, wanted: *const u8| libc::strncmp(at as *const _, wanted.cast(), NAME_BYTES) == 0;
    // An object file keeps all its sections in one unnamed segment.
    let any_segment = word(header + FILE_TYPE_OFFSET) == OBJECT_FILE;
    let mut command = header + HEADER_BYTES;
    let mut slide = 0;
    for _ in 0..word(header + COMMAND_COUNT_OFFSET) {
        if word(command) == SEGMENT_COMMAND {
            if matches(command + SEGMENT_NAME_OFFSET, c"__TEXT".as_ptr().cast()) {
                slide = (header as u64).wrapping_sub(long(command + SEGMENT_ADDRESS_OFFSET));
            }
            if any_segment || matches(command + SEGMENT_NAME_OFFSET, segment) {
                for index in 0..word(command + SEGMENT_SECTION_COUNT_OFFSET) as usize {
                    let record = command + SEGMENT_BYTES + index * SECTION_BYTES;
                    if matches(record, section) && matches(record + SECTION_SEGMENT_NAME_OFFSET, segment) {
                        return Some(Found {
                            record,
                            address: long(record + SECTION_ADDRESS_OFFSET),
                            size: long(record + SECTION_SIZE_OFFSET),
                            slide,
                        });
                    }
                }
            }
        }
        command += word(command + 4) as usize;
    }
    None
}
