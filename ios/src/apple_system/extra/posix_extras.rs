//! Additional Darwin POSIX, BSD sorting, resource limit, and filesystem C helpers.
//!
//! Used by `extra::register` to expose BSD `qsort_r`/`qsort_b`/`mergesort`/`heapsort`, `strlcat`,
//! `strcasestr`, `memmem`, `vasprintf`, `getrusage`, `getrlimit`/`setrlimit`, `confstr`,
//! `truncate`, `realpath`, `readlink`, `symlink`, `link`, `mkdtemp`, `futimes`, `chflags`,
//! `fchflags`, `backtrace_symbols`, and the `environ`/`optarg`/`optind` data symbols.
//!
//! Uses `crate::apple::services::paths`, `crate::apple_system::mach` (block layout),
//! `crate::loader::{symbols, varargs}`, and host `libc`.
//!
//! Main parts, in order: Darwin limit/confstr constants, `register`, BSD sorting entry points,
//! string/formatting helpers, resource/process helpers, and filesystem helpers.

use std::mem::MaybeUninit;

use crate::apple::core_data::foundation;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, Registry};
use crate::loader::varargs;

const DARWIN_RLIMIT_CPU: i32 = 0;
const DARWIN_RLIMIT_FSIZE: i32 = 1;
const DARWIN_RLIMIT_DATA: i32 = 2;
const DARWIN_RLIMIT_STACK: i32 = 3;
const DARWIN_RLIMIT_CORE: i32 = 4;
const DARWIN_RLIMIT_AS: i32 = 5;
const DARWIN_RLIMIT_MEMLOCK: i32 = 6;
const DARWIN_RLIMIT_NPROC: i32 = 7;
const DARWIN_RLIMIT_NOFILE: i32 = 8;
const DARWIN_RLIM_INFINITY: u64 = 0x7FFF_FFFF_FFFF_FFFF;

const CS_PATH: i32 = 1;
const CONFSTR_DARWIN_USER_FOLDER: i32 = 65536;
const CONFSTR_DARWIN_USER_TEMP_FOLDER: i32 = 65537;
const CONFSTR_DARWIN_USER_CACHE_FOLDER: i32 = 65538;

/// Apple's `mergesort` takes items of at least half a pointer.
const SMALLEST_MERGED_ITEM: usize = 4;

const FALLBACK_DEFAULT_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

extern "C" {
    fn ios_snprintf_impl(
        buffer: *mut libc::c_char,
        size: usize,
        format: *const libc::c_char,
        arguments: *const u64,
    ) -> i32;
}

/// Registers additional Darwin POSIX/BSD functions and `environ`/`opt*` data globals.
pub(super) fn register(registry: &mut Registry) {
    let empty_environment = leak([0usize; 1]);
    registry.data("environ", leak(empty_environment));
    registry.data("optarg", leak(0usize));
    registry.data("optind", leak(1i32));
    registry.data("opterr", leak(1i32));
    registry.data("optopt", leak(0i32));

    registry.function("qsort_r", bsd_reentrant_sort as usize);
    registry.function("qsort_b", bsd_block_sort as usize);
    registry.function("mergesort", bsd_mergesort as usize);
    registry.function("heapsort", bsd_heapsort as usize);
    registry.function("strlcat", ios_strlcat as usize);
    registry.function("strcasestr", ios_strcasestr as usize);
    registry.function("memmem", ios_memmem as usize);
    registry.function("vasprintf", ios_vasprintf as usize);
    registry.function("getrusage", ios_getrusage as usize);
    registry.function("getrlimit", ios_getrlimit as usize);
    registry.function("setrlimit", ios_setrlimit as usize);
    registry.function("confstr", ios_confstr as usize);
    registry.function("backtrace_symbols", ios_backtrace_symbols as usize);
    registry.function("truncate", libc::truncate as usize);
    registry.function("realpath", ios_realpath as usize);
    registry.function("readlink", libc::readlink as usize);
    registry.function("symlink", libc::symlink as usize);
    registry.function("link", libc::link as usize);
    registry.function("mkdtemp", libc::mkdtemp as usize);
    registry.function("futimes", ios_futimes as usize);
    registry.function("chflags", ios_noop_success as usize);
    registry.function("fchflags", ios_noop_success as usize);
}

/// BSD `qsort_r(base, count, width, thunk, compare)` where `compare(thunk, left, right)`.
extern "C" fn bsd_reentrant_sort(
    base: *mut u8,
    count: usize,
    width: usize,
    thunk: usize,
    compare: extern "C" fn(usize, *const u8, *const u8) -> i32,
) {
    if base.is_null() || count <= 1 || width == 0 {
        return;
    }
    sort_items(base, count, width, |left, right| compare(thunk, left, right));
}

/// BSD `qsort_b(base, count, width, block)`: `qsort` whose comparison is an Apple block,
/// `int (^)(const void *, const void *)`.
extern "C" fn bsd_block_sort(base: *mut u8, count: usize, width: usize, block: *const BlockHeader) {
    if base.is_null() || block.is_null() || count <= 1 || width == 0 {
        return;
    }
    let compare: extern "C" fn(*const BlockHeader, *const u8, *const u8) -> i32 =
        unsafe { std::mem::transmute((*block).invoke) };
    sort_items(base, count, width, |left, right| compare(block, left, right));
}

/// BSD `mergesort(base, count, width, compare)` returning `0` on success, `-1` on items under 4 bytes
/// (Apple's own rule) or when memory is out.
extern "C" fn bsd_mergesort(
    base: *mut u8,
    count: usize,
    width: usize,
    compare: extern "C" fn(*const u8, *const u8) -> i32,
) -> i32 {
    if width < SMALLEST_MERGED_ITEM {
        super::set_errno(libc::EINVAL);
        return -1;
    }
    let sorted =
        base.is_null() || count <= 1 || { sort_stably(base, count, width, &mut |left, right| compare(left, right)) };
    if !sorted {
        super::set_errno(libc::ENOMEM);
        return -1;
    }
    0
}

/// BSD `heapsort(base, count, width, compare)` returning `0` on success, `-1` on invalid arguments.
extern "C" fn bsd_heapsort(
    base: *mut u8,
    count: usize,
    width: usize,
    compare: extern "C" fn(*const u8, *const u8) -> i32,
) -> i32 {
    if width == 0 {
        super::set_errno(libc::EINVAL);
        return -1;
    }
    if !base.is_null() && count > 1 {
        sort_items(base, count, width, |left, right| compare(left, right));
    }
    0
}

/// Sorts in place of C's own sorts, with or without room for the stable one.
fn sort_items(base: *mut u8, count: usize, width: usize, mut compare: impl FnMut(*const u8, *const u8) -> i32) {
    if !sort_stably(base, count, width, &mut compare) {
        sort_in_place(base, count, width, &mut compare);
    }
}

/// Stable index-based sort so caller comparators always inspect intact item buffers.
///
/// False, with nothing moved, when there is no memory for its lists.
///
/// A comparison that contradicts itself (games shuffle with random ones) only
/// gives an odd order, as in C; Rust's own sort may stop the program on one.
fn sort_stably(
    base: *mut u8,
    count: usize,
    width: usize,
    compare: &mut impl FnMut(*const u8, *const u8) -> i32,
) -> bool {
    // Bytes that may be unset: the padding inside a game's records.
    let mut snapshot: Vec<MaybeUninit<u8>> = Vec::new();
    let (mut order, mut merged): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let total_bytes = count.saturating_mul(width);
    if snapshot.try_reserve_exact(total_bytes).is_err()
        || order.try_reserve_exact(count).is_err()
        || merged.try_reserve_exact(count).is_err()
    {
        return false;
    }
    order.extend(0..count);
    merged.extend(0..count);
    // The array is not moved until the order is known, so comparators get pointers
    // into it, as C's sorts give them.
    let item = |index: usize| unsafe { base.add(index * width).cast_const() };
    let mut run = 1;
    while run < count {
        for start in (0..count).step_by(run.saturating_mul(2)) {
            let middle = (start + run).min(count);
            let end = (middle + run).min(count);
            let (mut left, mut right) = (start, middle);
            for slot in &mut merged[start..end] {
                let take_right = left == middle || (right < end && compare(item(order[right]), item(order[left])) < 0);
                let next = if take_right { &mut right } else { &mut left };
                *slot = order[*next];
                *next += 1;
            }
        }
        std::mem::swap(&mut order, &mut merged);
        run = run.saturating_mul(2);
    }
    unsafe {
        std::ptr::copy_nonoverlapping(base.cast_const().cast(), snapshot.as_mut_ptr(), total_bytes);
        for (slot, original) in order.into_iter().enumerate() {
            let from = snapshot.as_ptr().add(original * width);
            std::ptr::copy_nonoverlapping(from.cast(), base.add(slot * width), width);
        }
    }
    true
}

/// Heap sort needing no memory of its own.
fn sort_in_place(base: *mut u8, count: usize, width: usize, compare: &mut impl FnMut(*const u8, *const u8) -> i32) {
    let item = |index: usize| unsafe { base.add(index * width) };
    let swap = |one: usize, other: usize| unsafe {
        std::ptr::swap_nonoverlapping(item(one).cast::<MaybeUninit<u8>>(), item(other).cast(), width);
    };
    let mut sink = |mut parent: usize, end: usize| loop {
        let mut child = 2 * parent + 1;
        if child >= end {
            break;
        }
        if child + 1 < end && compare(item(child), item(child + 1)) < 0 {
            child += 1;
        }
        if compare(item(parent), item(child)) >= 0 {
            break;
        }
        swap(parent, child);
        parent = child;
    };
    for parent in (0..count / 2).rev() {
        sink(parent, count);
    }
    for end in (1..count).rev() {
        swap(0, end);
        sink(0, end);
    }
}

extern "C" fn ios_strlcat(destination: *mut u8, source: *const u8, size: usize) -> usize {
    if source.is_null() {
        return 0;
    }
    let source_bytes = unsafe { varargs::null_terminated_bytes(source as *const libc::c_char) };
    if destination.is_null() || size == 0 {
        return source_bytes.len();
    }
    let mut destination_length = 0usize;
    while destination_length < size && unsafe { *destination.add(destination_length) } != 0 {
        destination_length += 1;
    }
    if destination_length == size {
        return size + source_bytes.len();
    }
    let copy = source_bytes.len().min(size - destination_length - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(source_bytes.as_ptr(), destination.add(destination_length), copy);
        *destination.add(destination_length + copy) = 0;
    }
    destination_length + source_bytes.len()
}

extern "C" fn ios_strcasestr(haystack: *const u8, needle: *const u8) -> *const u8 {
    if haystack.is_null() || needle.is_null() {
        return std::ptr::null();
    }
    let hay = unsafe { varargs::null_terminated_bytes(haystack as *const libc::c_char) };
    let need = unsafe { varargs::null_terminated_bytes(needle as *const libc::c_char) };
    if need.is_empty() {
        return haystack;
    }
    if need.len() > hay.len() {
        return std::ptr::null();
    }
    for offset in 0..=hay.len() - need.len() {
        if hay[offset..offset + need.len()].eq_ignore_ascii_case(need) {
            return unsafe { haystack.add(offset) };
        }
    }
    std::ptr::null()
}

extern "C" fn ios_memmem(
    haystack: *const u8,
    haystack_length: usize,
    needle: *const u8,
    needle_length: usize,
) -> *const u8 {
    if needle_length == 0 {
        return haystack;
    }
    if haystack.is_null() || needle.is_null() || needle_length > haystack_length {
        return std::ptr::null();
    }
    let hay = unsafe { std::slice::from_raw_parts(haystack, haystack_length) };
    let need = unsafe { std::slice::from_raw_parts(needle, needle_length) };
    hay.windows(needle_length)
        .position(|window| window == need)
        .map_or(std::ptr::null(), |offset| unsafe { haystack.add(offset) })
}

extern "C" fn ios_vasprintf(out: *mut *mut libc::c_char, format: *const libc::c_char, arguments: *const u64) -> i32 {
    if out.is_null() || format.is_null() {
        return -1;
    }
    let needed = unsafe { ios_snprintf_impl(std::ptr::null_mut(), 0, format, arguments) };
    if needed < 0 {
        unsafe { *out = std::ptr::null_mut() };
        return -1;
    }
    let buffer = unsafe { libc::malloc(needed as usize + 1) } as *mut libc::c_char;
    if buffer.is_null() {
        unsafe { *out = std::ptr::null_mut() };
        return -1;
    }
    let written = unsafe { ios_snprintf_impl(buffer, needed as usize + 1, format, arguments) };
    if written < 0 {
        unsafe {
            libc::free(buffer as *mut _);
            *out = std::ptr::null_mut();
        }
        return -1;
    }
    unsafe { *out = buffer };
    written
}

extern "C" fn ios_getrusage(who: i32, usage: *mut libc::rusage) -> i32 {
    if usage.is_null() {
        super::set_errno(libc::EFAULT);
        return -1;
    }
    unsafe { libc::getrusage(who, usage) }
}

fn host_rlimit_resource(darwin_resource: i32) -> Option<i32> {
    Some(match darwin_resource {
        DARWIN_RLIMIT_CPU => libc::RLIMIT_CPU as i32,
        DARWIN_RLIMIT_FSIZE => libc::RLIMIT_FSIZE as i32,
        DARWIN_RLIMIT_DATA => libc::RLIMIT_DATA as i32,
        DARWIN_RLIMIT_STACK => libc::RLIMIT_STACK as i32,
        DARWIN_RLIMIT_CORE => libc::RLIMIT_CORE as i32,
        DARWIN_RLIMIT_AS => libc::RLIMIT_AS as i32,
        DARWIN_RLIMIT_MEMLOCK => libc::RLIMIT_MEMLOCK as i32,
        DARWIN_RLIMIT_NPROC => libc::RLIMIT_NPROC as i32,
        DARWIN_RLIMIT_NOFILE => libc::RLIMIT_NOFILE as i32,
        _ => return None,
    })
}

fn rlimit_to_darwin(value: libc::rlim_t) -> u64 {
    if value == libc::RLIM_INFINITY {
        DARWIN_RLIM_INFINITY
    } else {
        value as u64
    }
}

fn rlimit_from_darwin(value: u64) -> libc::rlim_t {
    if value == DARWIN_RLIM_INFINITY {
        libc::RLIM_INFINITY
    } else {
        value as libc::rlim_t
    }
}

extern "C" fn ios_getrlimit(resource: i32, limit: *mut libc::rlimit) -> i32 {
    let Some(host) = host_rlimit_resource(resource) else {
        super::set_errno(libc::EINVAL);
        return -1;
    };
    if limit.is_null() {
        super::set_errno(libc::EFAULT);
        return -1;
    }
    let mut host_limit: libc::rlimit = unsafe { std::mem::zeroed() };
    let result = unsafe { libc::getrlimit(host as _, &mut host_limit) };
    if result == 0 {
        unsafe {
            (*limit).rlim_cur = rlimit_to_darwin(host_limit.rlim_cur) as libc::rlim_t;
            (*limit).rlim_max = rlimit_to_darwin(host_limit.rlim_max) as libc::rlim_t;
        }
    }
    result
}

extern "C" fn ios_setrlimit(resource: i32, limit: *const libc::rlimit) -> i32 {
    let Some(host) = host_rlimit_resource(resource) else {
        super::set_errno(libc::EINVAL);
        return -1;
    };
    if limit.is_null() {
        super::set_errno(libc::EFAULT);
        return -1;
    }
    let host_limit = unsafe {
        libc::rlimit {
            rlim_cur: rlimit_from_darwin((*limit).rlim_cur as u64),
            rlim_max: rlimit_from_darwin((*limit).rlim_max as u64),
        }
    };
    unsafe { libc::setrlimit(host as _, &host_limit) }
}

extern "C" fn ios_confstr(name: i32, buffer: *mut u8, length: usize) -> usize {
    let value = match name {
        CS_PATH => FALLBACK_DEFAULT_PATH.to_string(),
        CONFSTR_DARWIN_USER_FOLDER => format!("{}/", foundation::home()),
        CONFSTR_DARWIN_USER_TEMP_FOLDER => format!("{}/tmp/", foundation::home()),
        CONFSTR_DARWIN_USER_CACHE_FOLDER => format!("{}/Library/Caches/", foundation::home()),
        _ => {
            super::set_errno(libc::EINVAL);
            return 0;
        }
    };
    let needed = value.len() + 1;
    if !buffer.is_null() && length > 0 {
        let copy = value.len().min(length - 1);
        unsafe {
            std::ptr::copy_nonoverlapping(value.as_ptr(), buffer, copy);
            *buffer.add(copy) = 0;
        }
    }
    needed
}

extern "C" fn ios_backtrace_symbols(_addresses: usize, count: i32) -> usize {
    if count <= 0 {
        return 0;
    }
    let total = count as usize;
    let pointer_bytes = total * std::mem::size_of::<usize>();
    let block = unsafe { libc::calloc(1, pointer_bytes + 1) } as *mut usize;
    if !block.is_null() {
        let empty_text = block as usize + pointer_bytes;
        for index in 0..total {
            unsafe { *block.add(index) = empty_text };
        }
    }
    block as usize
}

extern "C" fn ios_realpath(path: *const libc::c_char, resolved: *mut libc::c_char) -> *mut libc::c_char {
    if path.is_null() {
        super::set_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    unsafe { libc::realpath(path, resolved) }
}

extern "C" fn ios_futimes(descriptor: i32, times: *const libc::timeval) -> i32 {
    let specs = if times.is_null() {
        None
    } else {
        let pair = unsafe { std::slice::from_raw_parts(times, 2) };
        Some([
            libc::timespec {
                tv_sec: pair[0].tv_sec,
                tv_nsec: pair[0].tv_usec * 1000,
            },
            libc::timespec {
                tv_sec: pair[1].tv_sec,
                tv_nsec: pair[1].tv_usec * 1000,
            },
        ])
    };
    let pointer = specs.as_ref().map_or(std::ptr::null(), |pair| pair.as_ptr());
    unsafe { libc::futimens(descriptor, pointer) }
}

extern "C" fn ios_noop_success() -> i32 {
    0
}
