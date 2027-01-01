//! Rarer system calls: temporary files and pipes with open flags, time used, quick endings and radix sorting.
//!
//! Used by `super::register`. Uses `crate::apple_system::io` (Apple's open flags), the host's `libc`,
//! blocks from `crate::apple_system::mach` and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, temporary files, open files' numbers, endings, memory with
//! options, and sorting texts by their bytes.

use libc::{c_char, c_int};

use crate::apple_system::io::open_flags;
use crate::apple_system::mach::{block_copy, call_block, BlockHeader};
use crate::loader::symbols::Registry;

/// `MALLOC_ZONE_MALLOC_OPTION_CLEAR`.
const CLEARED: u64 = 1;
/// The smallest place `posix_memalign` takes.
const SMALLEST_ALIGNMENT: usize = 8;

extern "C" {
    fn mkostemps(template: *mut c_char, ending: c_int, flags: c_int) -> c_int;
    fn dup3(from: c_int, to: c_int, flags: c_int) -> c_int;
    fn quick_exit(status: c_int) -> !;
    fn at_quick_exit(function: extern "C" fn()) -> c_int;
    fn times(used: usize) -> libc::clock_t;
    fn __cxa_atexit(callback: usize, argument: usize, library: usize) -> i32;
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "mkostemp": temporary_file, "mkostemps": temporary_file_with_ending, "pipe2": pipe_with_flags,
        "dup3": duplicate_with_flags, "times": times, "quick_exit": quick_exit, "at_quick_exit": at_quick_exit,
        "atexit_b": block_at_exit, "radixsort": sort_by_bytes, "sradixsort": sort_by_bytes,
        "malloc_zone_malloc_with_options": memory_with_options,
        "malloc_type_zone_malloc_with_options": typed_memory_with_options,
        "catopen": open_catalog, "catgets": read_catalog, "catclose": close_catalog,
    );
}

/// POSIX `<nl_types.h>` message catalog stubs: iOS ships no `.cat` catalogs, so `catopen` fails
/// with `ENOENT`, `catgets` returns the caller's fallback string, and `catclose` fails with `EBADF`.
extern "C" fn open_catalog(_name: *const c_char, _flag: c_int) -> isize {
    super::set_errno(libc::ENOENT);
    -1
}

extern "C" fn read_catalog(
    _catalog: isize,
    _set_number: c_int,
    _message_number: c_int,
    fallback: *const c_char,
) -> *const c_char {
    super::set_errno(libc::EBADF);
    fallback
}

extern "C" fn close_catalog(_catalog: isize) -> c_int {
    super::set_errno(libc::EBADF);
    -1
}

unsafe extern "C" fn temporary_file(template: *mut c_char, flags: i32) -> i32 {
    mkostemps(template, 0, open_flags(flags))
}

unsafe extern "C" fn temporary_file_with_ending(template: *mut c_char, ending: i32, flags: i32) -> i32 {
    mkostemps(template, ending, open_flags(flags))
}

unsafe extern "C" fn pipe_with_flags(ends: *mut i32, flags: i32) -> i32 {
    libc::pipe2(ends, open_flags(flags))
}

unsafe extern "C" fn duplicate_with_flags(from: i32, to: i32, flags: i32) -> i32 {
    dup3(from, to, open_flags(flags))
}

unsafe extern "C" fn block_at_exit(block: usize) -> i32 {
    extern "C" fn run(block: usize) {
        unsafe { call_block(block) };
    }
    __cxa_atexit(run as usize, block_copy(block as *mut BlockHeader) as usize, 0)
}

unsafe extern "C" fn memory_with_options(_zone: usize, alignment: usize, size: usize, options: u64) -> usize {
    let mut place = std::ptr::null_mut();
    let alignment = alignment.max(SMALLEST_ALIGNMENT);
    if crate::apple_system::heap::posix_memalign(&mut place, alignment, size) != 0 {
        return 0;
    }
    if options & CLEARED != 0 {
        std::ptr::write_bytes(place.cast::<u8>(), 0, size);
    }
    place as usize
}

unsafe extern "C" fn typed_memory_with_options(
    zone: usize,
    alignment: usize,
    size: usize,
    _type_number: u64,
    options: u64,
) -> usize {
    memory_with_options(zone, alignment, size, options)
}

/// `radixsort(texts, count, table, end)`: each text runs up to a byte `end` stands for; the table (or none)
/// gives each byte its place in the order. Equal texts stay as they were, as `sradixsort` promises.
unsafe extern "C" fn sort_by_bytes(texts: *mut *const u8, count: i32, table: *const u8, end: u32) -> i32 {
    let Ok(count) = usize::try_from(count) else {
        super::set_errno(libc::EINVAL);
        return -1;
    };
    if count < 2 {
        return 0;
    }
    let place = |byte: u8| {
        if table.is_null() {
            byte
        } else {
            *table.add(byte as usize)
        }
    };
    let end = end as u8;
    let end_place = place(end);
    let key = |text: *const u8| {
        (0..)
            .map(move |i| *text.add(i))
            .take_while(move |&byte| byte != end)
            .map(place)
    };
    std::slice::from_raw_parts_mut(texts, count).sort_by(|&first, &second| {
        // The end counts as a byte too, so a text may come after a longer one if the table says so.
        key(first)
            .chain(std::iter::once(end_place))
            .cmp(key(second).chain(std::iter::once(end_place)))
    });
    0
}
